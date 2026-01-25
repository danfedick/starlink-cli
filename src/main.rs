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
    device_client::DeviceClient,
    request::Request as RequestType,
    response::Response as ResponseType,
    DishState, GetLocationRequest, GetStatusRequest, RebootRequest, SpeedTestRequest,
    StartDishStowRequest, WifiGetClientsRequest,
};

const DISH_ADDR: &str = "http://192.168.100.1:9200";

#[derive(Parser)]
#[command(name = "starlink")]
#[command(author = "Dan Fedick")]
#[command(version = "0.1.0")]
#[command(about = "CLI for Starlink dish local gRPC API", long_about = None)]
struct Cli {
    /// Output in JSON format
    #[arg(short, long, global = true)]
    json: bool,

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
    Reboot,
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
    uptime_seconds: u32,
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
    signal_strength: i32,
    interface: String,
    snr: i32,
    rx_rate_mbps: f32,
    tx_rate_mbps: f32,
}

#[derive(Serialize)]
struct SpeedtestOutput {
    download_mbps: f32,
    upload_mbps: f32,
    latency_ms: f32,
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

async fn connect() -> Result<DeviceClient<Channel>> {
    DeviceClient::connect(DISH_ADDR).await.context(
        "Failed to connect to Starlink dish at 192.168.100.1:9200. \
         Make sure you are connected to the Starlink network.",
    )
}

fn format_mac(mac: &[u8]) -> String {
    mac.iter()
        .map(|b| format!("{:02X}", b))
        .collect::<Vec<_>>()
        .join(":")
}

fn format_uptime(seconds: u32) -> String {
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

fn state_to_string(state: i32) -> String {
    match DishState::try_from(state) {
        Ok(DishState::Unknown) => "UNKNOWN".to_string(),
        Ok(DishState::Connected) => "CONNECTED".to_string(),
        Ok(DishState::Booting) => "BOOTING".to_string(),
        Ok(DishState::Searching) => "SEARCHING".to_string(),
        Ok(DishState::Stowed) => "STOWED".to_string(),
        Ok(DishState::ThermalShutdown) => "THERMAL_SHUTDOWN".to_string(),
        Ok(DishState::Sleeping) => "SLEEPING".to_string(),
        Ok(DishState::Moving) => "MOVING".to_string(),
        Err(_) => format!("UNKNOWN({})", state),
    }
}

fn state_colored(state: i32) -> ColoredString {
    let s = state_to_string(state);
    match DishState::try_from(state) {
        Ok(DishState::Connected) => s.green().bold(),
        Ok(DishState::Booting) | Ok(DishState::Searching) | Ok(DishState::Moving) => s.yellow(),
        Ok(DishState::ThermalShutdown) => s.red().bold(),
        Ok(DishState::Stowed) | Ok(DishState::Sleeping) => s.blue(),
        _ => s.white(),
    }
}

async fn cmd_status(json: bool) -> Result<()> {
    let mut client = connect().await?;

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
            state: state_to_string(status.state),
            uptime_seconds: status.uptime_s,
            snr: status.snr,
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
                state_colored(status.state)
            );
            println!(
                "  {} {}",
                "Uptime:".white().bold(),
                format_uptime(status.uptime_s).green()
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

async fn cmd_clients(json: bool) -> Result<()> {
    let mut client = connect().await?;

    let request = spacex::api::device::Request {
        id: 1,
        epoch_id: 0,
        target_id: String::new(),
        request: Some(RequestType::WifiGetClients(WifiGetClientsRequest {})),
    };

    let response = client
        .handle(request)
        .await
        .context("Failed to get WiFi clients")?;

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
                mac_address: format_mac(&c.mac_address),
                ip_address: c.ip_address.clone(),
                signal_strength: c.signal_strength,
                interface: c.iface_name.clone(),
                snr: c.snr,
                rx_rate_mbps: c.rx_rate as f32 / 1000.0,
                tx_rate_mbps: c.tx_rate as f32 / 1000.0,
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
                        "      Signal: {} dBm  SNR: {} dB",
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

async fn cmd_reboot(json: bool) -> Result<()> {
    let mut client = connect().await?;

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
    let success = matches!(resp.response, Some(ResponseType::DishReboot(_)));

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

async fn cmd_stow(json: bool, unstow: bool) -> Result<()> {
    let mut client = connect().await?;

    let request = spacex::api::device::Request {
        id: 1,
        epoch_id: 0,
        target_id: String::new(),
        request: Some(RequestType::DishStow(StartDishStowRequest { unstow })),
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

async fn cmd_speedtest(json: bool) -> Result<()> {
    if !json {
        println!(
            "{} {}",
            "⏳".yellow(),
            "Running speed test... this may take a minute.".white()
        );
    }

    let mut client = connect().await?;

    let request = spacex::api::device::Request {
        id: 1,
        epoch_id: 0,
        target_id: String::new(),
        request: Some(RequestType::SpeedTest(SpeedTestRequest {})),
    };

    let response = client
        .handle(request)
        .await
        .context("Failed to run speed test")?;

    let resp = response.into_inner();
    if let Some(ResponseType::SpeedTest(result)) = resp.response {
        let output = SpeedtestOutput {
            download_mbps: result.download_bps / 1_000_000.0,
            upload_mbps: result.upload_bps / 1_000_000.0,
            latency_ms: result.latency_ms,
        };

        if json {
            println!("{}", serde_json::to_string_pretty(&output)?);
        } else {
            println!();
            println!("{}", "═══ Speed Test Results ═══".cyan().bold());
            println!();
            println!(
                "  {} {:.2} Mbps",
                "Download:".white().bold(),
                output.download_mbps.to_string().green()
            );
            println!(
                "  {} {:.2} Mbps",
                "Upload:  ".white().bold(),
                output.upload_mbps.to_string().green()
            );
            println!(
                "  {} {:.1} ms",
                "Latency: ".white().bold(),
                output.latency_ms
            );
        }
    } else {
        return Err(anyhow!("Unexpected response from dish"));
    }

    Ok(())
}

async fn cmd_location(json: bool) -> Result<()> {
    let mut client = connect().await?;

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

    let result = match cli.command {
        Commands::Status => cmd_status(cli.json).await,
        Commands::Clients => cmd_clients(cli.json).await,
        Commands::Reboot => cmd_reboot(cli.json).await,
        Commands::Stow { unstow } => cmd_stow(cli.json, unstow).await,
        Commands::Speedtest => cmd_speedtest(cli.json).await,
        Commands::Location => cmd_location(cli.json).await,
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
