# starlink-cli

A command-line interface for interacting with your Starlink dish's local gRPC API.

## Features

- **Status** - Get dish status including state, uptime, SNR, latency, and throughput
- **Clients** - List WiFi clients connected to the Starlink router
- **Reboot** - Reboot the dish remotely
- **Stow** - Stow or unstow the dish for transport or storage
- **Speedtest** - Run a speed test through the dish
- **Location** - Get the dish's GPS location (if enabled)

All commands support both human-readable colored output and JSON output for scripting.

## Requirements

- You must be connected to your Starlink network
- The dish must be reachable at `192.168.100.1:9200`

## Installation

### From source

```bash
# Make sure you have Rust installed
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh

# Clone and build
git clone https://github.com/danfedick/starlink-cli.git
cd starlink-cli
cargo build --release

# The binary will be at ./target/release/starlink
# Optionally, copy it to your PATH
cp ./target/release/starlink ~/.local/bin/
```

## Usage

```bash
# Get dish status
starlink status

# Get status in JSON format
starlink status --json

# List connected WiFi clients
starlink clients

# Reboot the dish
starlink reboot

# Stow the dish
starlink stow

# Unstow the dish
starlink stow --unstow

# Run a speed test
starlink speedtest

# Get dish location (if enabled)
starlink location
```

### Example Output

```
═══ Starlink Dish Status ═══

  State: CONNECTED
  Uptime: 5d 12h 34m 56s
  Software: 2024.01.15.mr12345
  Hardware: rev3_proto2

── Network ──
  SNR: 9.2 dB
  Latency: 28.5 ms
  Packet Loss: 0.1%
  Throughput: ↓ 150.23 Mbps  ↑ 25.67 Mbps

── Obstructions ──
  Currently Obstructed: No
  Fraction Obstructed: 0.5%
```

### JSON Output

Use the `--json` flag for JSON output, useful for scripting:

```bash
starlink status --json | jq '.uptime_seconds'
```

## Error Handling

If the dish is unreachable, you'll get a helpful error message:

```
Error: Failed to connect to Starlink dish at 192.168.100.1:9200. Make sure you are connected to the Starlink network.
```

## Building

Requires:
- Rust 1.70+
- Protocol Buffers compiler (`protoc`)

```bash
# Install protoc on Debian/Ubuntu
sudo apt-get install protobuf-compiler

# Or download from https://github.com/protocolbuffers/protobuf/releases

# Build
cargo build --release
```

## License

MIT

## Author

Dan Fedick
