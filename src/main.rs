use anyhow::{anyhow, Context, Result};
use clap::{Parser, Subcommand};
use colored::*;
use serde::Serialize;
use tonic::transport::Channel;

pub mod spacex {
    pub mod api {
        pub mod status {
            tonic::include_proto!("space_x.api.status");
        }
        pub mod device {
            tonic::include_proto!("space_x.api.device");
        }
    }
}

use spacex::api::device::{
    device_client::DeviceClient, dish_outage::Cause as OutageCause,
    request::Request as RequestType, response::Response as ResponseType,
    wifi_client::Interface as WifiInterface, DishOutage, DishStowRequest, GetLocationRequest,
    GetSpeedtestStatusRequest, GetStatusRequest, RebootRequest, SpeedtestError, SpeedtestStatus,
    StartSpeedtestRequest, WifiGetClientsRequest,
};

const DISH_ADDR: &str = "http://192.168.100.1:9200";
const ROUTER_ADDR: &str = "http://192.168.1.1:9000";
// The router rejects speed test durations >= 25s.
const SPEEDTEST_DURATION_S: i32 = 20;
// Up/down phases run sequentially (~2x duration) plus ~10s router overhead.
const SPEEDTEST_EXPECTED_S: u64 = SPEEDTEST_DURATION_S as u64 * 2 + 10;
const PROGRESS_BAR_WIDTH: usize = 20;

#[derive(Parser)]
#[command(name = "starlink")]
#[command(author = "Dan Fedick")]
#[command(version = "0.1.0")]
#[command(about = "CLI for Starlink dish local gRPC API", long_about = None)]
struct Cli {
    /// Output in JSON format
    #[arg(short, long, global = true)]
    json: bool,

    /// gRPC endpoint (host:port) of the dish or router
    #[arg(long, global = true)]
    target: Option<String>,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Get dish status (state, uptime, SNR, latency, throughput)
    Status,
    /// List WiFi clients connected to the router
    Clients,
    /// Reboot the dish
    Reboot {
        /// Skip the confirmation prompt
        #[arg(long)]
        yes: bool,
    },
    /// Stow the dish for transport or storage
    Stow {
        /// Unstow the dish instead of stowing
        #[arg(short, long)]
        unstow: bool,
    },
    /// Run a speed test
    Speedtest,
    /// Get dish GPS location (if enabled in dish config)
    Location,
}

#[derive(Serialize)]
struct StatusOutput {
    state: String,
    uptime_seconds: u64,
    snr: f32,
    pop_ping_latency_ms: f32,
    pop_ping_drop_rate: f32,
    downlink_throughput_mbps: f32,
    uplink_throughput_mbps: f32,
    software_version: String,
    hardware_version: String,
    currently_obstructed: bool,
    fraction_obstructed: f32,
}

#[derive(Serialize)]
struct ClientOutput {
    name: String,
    mac_address: String,
    ip_address: String,
    signal_strength: f32,
    interface: String,
    snr: f32,
    rx_rate_mbps: f32,
    tx_rate_mbps: f32,
}

#[derive(Serialize)]
struct SpeedtestOutput {
    download_mbps: f32,
    download_stdev_mbps: f32,
    upload_mbps: f32,
    upload_stdev_mbps: f32,
    latency_ms: Option<f32>,
}

#[derive(Serialize)]
struct LocationOutput {
    latitude: f64,
    longitude: f64,
    altitude_meters: f64,
}

#[derive(Serialize)]
struct SimpleMessage {
    success: bool,
    message: String,
}

fn endpoint(addr: &str) -> String {
    if addr.contains("://") {
        addr.to_string()
    } else {
        format!("http://{addr}")
    }
}

async fn connect(addr: &str) -> Result<DeviceClient<Channel>> {
    DeviceClient::connect(endpoint(addr)).await.context(format!(
        "Failed to connect to Starlink device at {addr}. Make sure you are on the local network."
    ))
}

fn format_uptime(seconds: u64) -> String {
    let days = seconds / 86400;
    let hours = (seconds % 86400) / 3600;
    let mins = (seconds % 3600) / 60;
    let secs = seconds % 60;

    if days > 0 {
        format!("{}d {}h {}m {}s", days, hours, mins, secs)
    } else if hours > 0 {
        format!("{}h {}m {}s", hours, mins, secs)
    } else if mins > 0 {
        format!("{}m {}s", mins, secs)
    } else {
        format!("{}s", secs)
    }
}

// No state field in the API; no outage means connected.
fn outage_state(outage: &Option<DishOutage>) -> String {
    match outage.as_ref() {
        None => "CONNECTED".to_string(),
        Some(outage) => match OutageCause::try_from(outage.cause) {
            Ok(OutageCause::NoSchedule) => "SEARCHING".to_string(),
            Ok(cause) => cause.as_str_name().to_string(),
            Err(_) => format!("OUTAGE({})", outage.cause),
        },
    }
}

fn state_colored(state: &str) -> ColoredString {
    match state {
        "CONNECTED" => state.green().bold(),
        "THERMAL_SHUTDOWN" => state.red().bold(),
        "STOWED" | "SLEEPING" => state.blue(),
        _ => state.yellow(),
    }
}

async fn cmd_status(json: bool, target: &str) -> Result<()> {
    let mut client = connect(target).await?;

    let request = spacex::api::device::Request {
        id: 1,
        epoch_id: 0,
        target_id: String::new(),
        request: Some(RequestType::GetStatus(GetStatusRequest {})),
    };

    let response = client
        .handle(request)
        .await
        .context("Failed to get dish status")?;

    let resp = response.into_inner();
    if let Some(ResponseType::DishGetStatus(status)) = resp.response {
        let device_info = status.device_info.as_ref();
        let obstruction = status.obstruction_stats.as_ref();

        let output = StatusOutput {
            state: outage_state(&status.outage),
            uptime_seconds: status.device_state.as_ref().map(|d| d.uptime_s).unwrap_or(0),
            // SNR was removed from the dish API; approximate it from signal_quality (0.0-1.0).
            snr: status.signal_quality * 10.0,
            pop_ping_latency_ms: status.pop_ping_latency_ms,
            pop_ping_drop_rate: status.pop_ping_drop_rate,
            downlink_throughput_mbps: status.downlink_throughput_bps / 1_000_000.0,
            uplink_throughput_mbps: status.uplink_throughput_bps / 1_000_000.0,
            software_version: device_info
                .map(|d| d.software_version.clone())
                .unwrap_or_default(),
            hardware_version: device_info
                .map(|d| d.hardware_version.clone())
                .unwrap_or_default(),
            currently_obstructed: obstruction.map(|o| o.currently_obstructed).unwrap_or(false),
            fraction_obstructed: obstruction.map(|o| o.fraction_obstructed).unwrap_or(0.0),
        };

        if json {
            println!("{}", serde_json::to_string_pretty(&output)?);
        } else {
            println!("{}", "═══ Starlink Dish Status ═══".cyan().bold());
            println!();
            println!(
                "  {} {}",
                "State:".white().bold(),
                state_colored(&output.state)
            );
            println!(
                "  {} {}",
                "Uptime:".white().bold(),
                format_uptime(output.uptime_seconds).green()
            );
            println!(
                "  {} {}",
                "Software:".white().bold(),
                output.software_version.white()
            );
            println!(
                "  {} {}",
                "Hardware:".white().bold(),
                output.hardware_version.white()
            );
            println!();
            println!("{}", "── Network ──".cyan());
            println!(
                "  {} {:.1} dB",
                "SNR:".white().bold(),
                output.snr
            );
            println!(
                "  {} {:.1} ms",
                "Latency:".white().bold(),
                output.pop_ping_latency_ms
            );
            println!(
                "  {} {:.1}%",
                "Packet Loss:".white().bold(),
                output.pop_ping_drop_rate * 100.0
            );
            println!(
                "  {} ↓ {:.2} Mbps  ↑ {:.2} Mbps",
                "Throughput:".white().bold(),
                output.downlink_throughput_mbps,
                output.uplink_throughput_mbps
            );
            println!();
            println!("{}", "── Obstructions ──".cyan());
            let obstructed_str = if output.currently_obstructed {
                "Yes".red().bold()
            } else {
                "No".green()
            };
            println!("  {} {}", "Currently Obstructed:".white().bold(), obstructed_str);
            println!(
                "  {} {:.1}%",
                "Fraction Obstructed:".white().bold(),
                output.fraction_obstructed * 100.0
            );
        }
    } else {
        return Err(anyhow!("Unexpected response from dish"));
    }

    Ok(())
}

async fn cmd_clients(json: bool, target: &str) -> Result<()> {
    let mut client = connect(target).await?;

    let request = spacex::api::device::Request {
        id: 1,
        epoch_id: 0,
        target_id: String::new(),
        request: Some(RequestType::WifiGetClients(WifiGetClientsRequest {})),
    };

    let response = match client.handle(request).await {
        Err(status) if status.code() == tonic::Code::Unimplemented => {
            return Err(anyhow!(
                "No WiFi client data at {target} (served by the Starlink router; \
                 unavailable in bypass mode)"
            ))
        }
        response => response.context("Failed to get WiFi clients")?,
    };

    let resp = response.into_inner();
    if let Some(ResponseType::WifiGetClients(clients_resp)) = resp.response {
        let clients: Vec<ClientOutput> = clients_resp
            .clients
            .iter()
            .map(|c| ClientOutput {
                name: if c.name.is_empty() {
                    "(unknown)".to_string()
                } else {
                    c.name.clone()
                },
                mac_address: c.mac_address.clone(),
                ip_address: c.ip_address.clone(),
                signal_strength: c.signal_strength,
                interface: if c.iface_name.is_empty() {
                    WifiInterface::try_from(c.iface)
                        .map(|i| i.as_str_name().to_string())
                        .unwrap_or_else(|_| "(unknown)".to_string())
                } else {
                    c.iface_name.clone()
                },
                snr: c.snr,
                rx_rate_mbps: c.rx_stats.as_ref().map(|s| s.rate_mbps as f32).unwrap_or(0.0),
                tx_rate_mbps: c.tx_stats.as_ref().map(|s| s.rate_mbps as f32).unwrap_or(0.0),
            })
            .collect();

        if json {
            println!("{}", serde_json::to_string_pretty(&clients)?);
        } else {
            println!("{}", "═══ WiFi Clients ═══".cyan().bold());
            println!();
            if clients.is_empty() {
                println!("  {}", "No WiFi clients connected".yellow());
            } else {
                for client in &clients {
                    println!(
                        "  {} {}",
                        "•".cyan(),
                        client.name.white().bold()
                    );
                    println!("      MAC: {}", client.mac_address.white());
                    println!("      IP:  {}", client.ip_address.green());
                    println!(
                        "      Signal: {:.1} dBm  SNR: {:.1} dB",
                        client.signal_strength, client.snr
                    );
                    println!(
                        "      Interface: {}",
                        client.interface.white()
                    );
                    println!(
                        "      Rate: ↓ {:.1} Mbps  ↑ {:.1} Mbps",
                        client.rx_rate_mbps, client.tx_rate_mbps
                    );
                    println!();
                }
                println!(
                    "  {} {} client(s) connected",
                    "Total:".white().bold(),
                    clients.len().to_string().green()
                );
            }
        }
    } else {
        return Err(anyhow!("Unexpected response from dish"));
    }

    Ok(())
}

fn confirm_reboot() -> Result<bool> {
    use std::io::{self, BufRead, Write};
    eprint!("Reboot the dish? [y/N]: ");
    io::stderr().flush()?;
    let mut line = String::new();
    io::stdin().lock().read_line(&mut line)?;
    Ok(matches!(line.trim().to_lowercase().as_str(), "y" | "yes"))
}

async fn cmd_reboot(json: bool, yes: bool, target: &str) -> Result<()> {
    if !yes && !confirm_reboot()? {
        return Err(anyhow!("Aborted: dish was not rebooted"));
    }

    let mut client = connect(target).await?;

    let request = spacex::api::device::Request {
        id: 1,
        epoch_id: 0,
        target_id: String::new(),
        request: Some(RequestType::Reboot(RebootRequest {})),
    };

    let response = client
        .handle(request)
        .await
        .context("Failed to reboot dish")?;

    let resp = response.into_inner();
    let success = matches!(resp.response, Some(ResponseType::Reboot(_)));

    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&SimpleMessage {
                success,
                message: if success {
                    "Dish is rebooting".to_string()
                } else {
                    "Reboot command sent but no confirmation received".to_string()
                },
            })?
        );
    } else if success {
        println!(
            "{} {}",
            "✓".green().bold(),
            "Dish is rebooting...".green()
        );
        println!(
            "  {}",
            "The dish will be unavailable for a few minutes.".white()
        );
    } else {
        println!(
            "{} {}",
            "?".yellow(),
            "Reboot command sent, but no confirmation received.".yellow()
        );
    }

    Ok(())
}

async fn cmd_stow(json: bool, unstow: bool, target: &str) -> Result<()> {
    let mut client = connect(target).await?;

    let request = spacex::api::device::Request {
        id: 1,
        epoch_id: 0,
        target_id: String::new(),
        request: Some(RequestType::DishStow(DishStowRequest { unstow })),
    };

    let response = client
        .handle(request)
        .await
        .context("Failed to stow/unstow dish")?;

    let resp = response.into_inner();
    let success = matches!(resp.response, Some(ResponseType::DishStow(_)));
    let action = if unstow { "unstow" } else { "stow" };

    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&SimpleMessage {
                success,
                message: if success {
                    format!("Dish {} command sent", action)
                } else {
                    format!("Dish {} command sent but no confirmation received", action)
                },
            })?
        );
    } else if success {
        let msg = if unstow {
            "Dish is unstowing..."
        } else {
            "Dish is stowing..."
        };
        println!("{} {}", "✓".green().bold(), msg.green());
    } else {
        println!(
            "{} {} command sent, but no confirmation received.",
            "?".yellow(),
            action.to_uppercase()
        );
    }

    Ok(())
}

fn bar_fill(elapsed_s: u64, total_s: u64, width: usize) -> usize {
    if total_s == 0 {
        return width;
    }
    ((elapsed_s * width as u64) / total_s).min(width as u64) as usize
}

#[cfg(test)]
mod tests {
    use super::{bar_fill, stdev_mbps};

    #[test]
    fn bar_scales_with_elapsed() {
        assert_eq!(bar_fill(0, 50, 20), 0);
        assert_eq!(bar_fill(25, 50, 20), 10);
        assert_eq!(bar_fill(50, 50, 20), 20);
        assert_eq!(bar_fill(99, 50, 20), 20);
    }

    #[test]
    fn stdev_of_samples() {
        assert_eq!(stdev_mbps(&[]), 0.0);
        let s = stdev_mbps(&[2.0, 4.0, 4.0, 4.0, 5.0, 5.0, 7.0, 9.0]);
        assert!((s - 2.0).abs() < 1e-6, "got {s}");
    }
}

fn median_mbps(samples: &[f32]) -> f32 {
    let mut values: Vec<f32> = samples.iter().copied().filter(|v| v.is_finite()).collect();
    if values.is_empty() {
        return 0.0;
    }
    values.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let mid = values.len() / 2;
    if values.len() % 2 == 1 {
        values[mid]
    } else {
        (values[mid - 1] + values[mid]) / 2.0
    }
}

fn stdev_mbps(samples: &[f32]) -> f32 {
    let values: Vec<f32> = samples.iter().copied().filter(|v| v.is_finite()).collect();
    if values.is_empty() {
        return 0.0;
    }
    let mean = values.iter().sum::<f32>() / values.len() as f32;
    let var = values.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / values.len() as f32;
    var.sqrt()
}

fn speedtest_err_name(code: i32) -> String {
    SpeedtestError::try_from(code)
        .map(|e| e.as_str_name().to_string())
        .unwrap_or_else(|_| format!("code {code}"))
}

async fn speedtest_status(
    client: &mut DeviceClient<tonic::transport::Channel>,
) -> Result<Option<SpeedtestStatus>> {
    let request = spacex::api::device::Request {
        id: 1,
        epoch_id: 0,
        target_id: String::new(),
        request: Some(RequestType::GetSpeedtestStatus(
            GetSpeedtestStatusRequest {},
        )),
    };
    let resp = client
        .handle(request)
        .await
        .context("Failed to poll speed test")?;
    match resp.into_inner().response {
        Some(ResponseType::GetSpeedtestStatus(s)) => Ok(s.status),
        _ => Err(anyhow!("Unexpected response polling speed test")),
    }
}

async fn cmd_speedtest(json: bool, target: &str) -> Result<()> {
    use std::io::{IsTerminal, Write};

    // Only the router implements the async speedtest flow.
    let mut client = connect(target).await?;

    // Best-effort context; the dish address is fixed so --target is ignored here.
    if !json {
        match cmd_status(false, DISH_ADDR).await {
            Ok(()) => println!(),
            Err(e) => eprintln!("(dish status unavailable: {e:#})"),
        }
    }

    let before = speedtest_status(&mut client).await.ok().flatten();
    let before_id = before.as_ref().map(|s| s.id);
    let mut seen_running = before.as_ref().map(|s| s.running).unwrap_or(false);

    let start = spacex::api::device::Request {
        id: 1,
        epoch_id: 0,
        target_id: String::new(),
        request: Some(RequestType::StartSpeedtest(StartSpeedtestRequest {
            duration_s: SPEEDTEST_DURATION_S,
            send_telemetry: false,
        })),
    };
    match client.handle(start).await {
        Err(status) if status.code() == tonic::Code::Unimplemented => {
            return Err(anyhow!(
                "Speed test is not supported by this device's firmware"
            ))
        }
        response => {
            let resp = response.context("Failed to start speed test")?;
            if !matches!(
                resp.into_inner().response,
                Some(ResponseType::StartSpeedtest(_))
            ) {
                return Err(anyhow!("Unexpected response starting speed test"));
            }
        }
    }

    let use_bar = !json && std::io::stdout().is_terminal();
    if !json {
        if use_bar {
            print!("{} Starting speed test...", "\u{23f3}".yellow());
        } else {
            print!("{} Running speed test... ", "\u{23f3}".yellow());
        }
        std::io::stdout().flush()?;
    }

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(150);
    let mut test_started_at: Option<std::time::Instant> = None;
    let result = loop {
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        let poll = speedtest_status(&mut client).await;
        if !json {
            if use_bar {
                if let Ok(Some(st)) = &poll {
                    if st.running && test_started_at.is_none() {
                        test_started_at = Some(std::time::Instant::now());
                        println!();
                    }
                }
                match test_started_at {
                    None => {
                        print!(".");
                    }
                    Some(t0) => {
                        let total = SPEEDTEST_EXPECTED_S;
                        let elapsed = t0.elapsed().as_secs();
                        let filled = bar_fill(elapsed, total, PROGRESS_BAR_WIDTH);
                        print!(
                            "\r{} Testing [{}{}] {:>2}/{total}s",
                            "\u{23f3}".yellow(),
                            "#".repeat(filled).green(),
                            " ".repeat(PROGRESS_BAR_WIDTH - filled),
                            elapsed.min(99),
                        );
                    }
                }
            } else {
                print!(".");
            }
            std::io::stdout().flush()?;
        }
        match poll {
            Ok(Some(st)) => {
                seen_running |= st.running;
                if !st.running && (seen_running || Some(st.id) != before_id) {
                    break Ok(st);
                }
            }
            Ok(None) => {}
            Err(e) => break Err(e),
        }
        if std::time::Instant::now() > deadline {
            break Err(anyhow!("Timed out waiting for speed test to finish"));
        }
    };
    if !json {
        println!();
    }
    let status = result?;

    let up_err = status.up.as_ref().map(|d| d.err).unwrap_or(0);
    let down_err = status.down.as_ref().map(|d| d.err).unwrap_or(0);
    if up_err != 0 || down_err != 0 {
        return Err(anyhow!(
            "Speed test failed (up: {}, down: {})",
            speedtest_err_name(up_err),
            speedtest_err_name(down_err)
        ));
    }

    let down = status
        .down
        .as_ref()
        .map(|d| d.throughputs_mbps.clone())
        .unwrap_or_default();
    let up = status
        .up
        .as_ref()
        .map(|d| d.throughputs_mbps.clone())
        .unwrap_or_default();
    let output = SpeedtestOutput {
        download_mbps: median_mbps(&down),
        download_stdev_mbps: stdev_mbps(&down),
        upload_mbps: median_mbps(&up),
        upload_stdev_mbps: stdev_mbps(&up),
        latency_ms: None,
    };

        if json {
            println!("{}", serde_json::to_string_pretty(&output)?);
        } else {
            println!();
            println!("{}", "═══ Speed Test Results ═══".cyan().bold());
            println!();
            println!(
                "  {} {} Mbps (±{:.2})",
                "Download:".white().bold(),
                format!("{:.2}", output.download_mbps).green(),
                output.download_stdev_mbps
            );
            println!(
                "  {} {} Mbps (±{:.2})",
                "Upload:  ".white().bold(),
                format!("{:.2}", output.upload_mbps).green(),
                output.upload_stdev_mbps
            );
            match output.latency_ms {
                Some(ms) => println!("  {} {:.1} ms", "Latency: ".white().bold(), ms),
                None => println!(
                    "  {} {}",
                    "Latency: ".white().bold(),
                    "n/a (not reported by router speedtest)".white()
                ),
            }
        }

    Ok(())
}

async fn cmd_location(json: bool, target: &str) -> Result<()> {
    let mut client = connect(target).await?;

    let request = spacex::api::device::Request {
        id: 1,
        epoch_id: 0,
        target_id: String::new(),
        request: Some(RequestType::GetLocation(GetLocationRequest {})),
    };

    let response = client
        .handle(request)
        .await
        .context("Failed to get location")?;

    let resp = response.into_inner();
    if let Some(ResponseType::GetLocation(loc)) = resp.response {
        if let Some(lla) = loc.lla {
            let output = LocationOutput {
                latitude: lla.lat,
                longitude: lla.lon,
                altitude_meters: lla.alt,
            };

            if json {
                println!("{}", serde_json::to_string_pretty(&output)?);
            } else {
                println!("{}", "═══ Dish Location ═══".cyan().bold());
                println!();
                println!(
                    "  {} {:.6}°",
                    "Latitude: ".white().bold(),
                    output.latitude
                );
                println!(
                    "  {} {:.6}°",
                    "Longitude:".white().bold(),
                    output.longitude
                );
                println!(
                    "  {} {:.1} m",
                    "Altitude: ".white().bold(),
                    output.altitude_meters
                );
                println!();
                println!(
                    "  {} https://www.google.com/maps?q={:.6},{:.6}",
                    "Map:".white().bold(),
                    output.latitude,
                    output.longitude
                );
            }
        } else {
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&SimpleMessage {
                        success: false,
                        message: "Location not available. Enable location_request_mode in dish config.".to_string(),
                    })?
                );
            } else {
                println!(
                    "{} {}",
                    "✗".red(),
                    "Location not available.".red()
                );
                println!(
                    "  {}",
                    "Enable location_request_mode in dish configuration.".white()
                );
            }
        }
    } else {
        return Err(anyhow!("Unexpected response from dish"));
    }

    Ok(())
}

#[tokio::main]
async fn main() {
    let cli = Cli::parse();

    let dish = cli.target.as_deref().unwrap_or(DISH_ADDR);
    let router = cli.target.as_deref().unwrap_or(ROUTER_ADDR);
    let result = match &cli.command {
        Commands::Status => cmd_status(cli.json, dish).await,
        Commands::Clients => cmd_clients(cli.json, router).await,
        Commands::Reboot { yes } => cmd_reboot(cli.json, *yes, dish).await,
        Commands::Stow { unstow } => cmd_stow(cli.json, *unstow, dish).await,
        Commands::Speedtest => cmd_speedtest(cli.json, router).await,
        Commands::Location => cmd_location(cli.json, dish).await,
    };

    if let Err(e) = result {
        if cli.json {
            let msg = SimpleMessage {
                success: false,
                message: format!("{:#}", e),
            };
            eprintln!("{}", serde_json::to_string_pretty(&msg).unwrap());
        } else {
            eprintln!("{} {}", "Error:".red().bold(), format!("{:#}", e).red());
        }
        std::process::exit(1);
    }
}
