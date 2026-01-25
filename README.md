# starlink-cli 📡

A command-line interface for interacting with your Starlink dish's local gRPC API.

[![License: MIT](https://img.shields.io/badge/License-MIT-yellow.svg)](https://opensource.org/licenses/MIT)
[![Rust](https://img.shields.io/badge/rust-1.70%2B-blue.svg)](https://www.rust-lang.org/)

## Features

| Command | Description |
|---------|-------------|
| `status` | Dish state, uptime, SNR, latency, throughput, obstructions |
| `clients` | List WiFi clients with signal strength and interface |
| `speedtest` | Run download/upload speed test |
| `stow` | Stow/unstow dish for transport |
| `reboot` | Reboot the dish |
| `location` | Get GPS coordinates (if enabled) |

All commands support `--json` for scripting.

## Installation

### From crates.io (coming soon)
```bash
cargo install starlink-cli
```

### From source
```bash
# Prerequisites: Rust and protoc
cargo install --git https://github.com/danfedick/starlink-cli
```

### Prerequisites

- **Rust** 1.70+ ([install](https://rustup.rs))
- **protoc** (Protocol Buffers compiler)
  ```bash
  # Debian/Ubuntu
  sudo apt-get install protobuf-compiler
  
  # macOS
  brew install protobuf
  
  # Or download from https://github.com/protocolbuffers/protobuf/releases
  ```

## Usage

```bash
# Get dish status
starlink status

# JSON output for scripting
starlink status --json

# List connected devices
starlink clients

# Run speed test
starlink speedtest

# Stow for transport
starlink stow

# Unstow and resume
starlink stow --unstow

# Reboot dish
starlink reboot

# Get GPS location (requires app setting enabled)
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

```bash
# Parse with jq
starlink status --json | jq '.latency_ms'
starlink clients --json | jq '.[] | {name, ip: .ip_address}'

# Use in scripts
if [ $(starlink status --json | jq '.state') = '"CONNECTED"' ]; then
  echo "Dish is online"
fi
```

## Requirements

- Must be connected to your Starlink network
- Dish reachable at `192.168.100.1:9200` (default)

### Enabling Location Access

To use the `location` command:
1. Open Starlink mobile app
2. Log in to your account
3. Settings → Advanced → Debug Data
4. Enable "allow access on local network"

## Troubleshooting

### "Failed to connect to Starlink dish"
- Verify you're on the Starlink WiFi or wired to the router
- Test connectivity: `ping 192.168.100.1`
- If using bypass mode with your own router, ensure 192.168.100.1 is still routable

### Location returns empty
- Enable in Starlink app first (see above)
- Wait a moment for GPS lock after dish boot

### Speed test shows 0
- Dish may still be acquiring satellites
- Check `starlink status` for current state

## Limitations

- **Device pause/unpause**: Not available via local API (cloud-only feature)
- **Remote access**: Only works on local network
- **Starlink router required** for `clients` command (not available in bypass mode)

## How It Works

The Starlink dish exposes an unauthenticated gRPC endpoint on `192.168.100.1:9200`. This CLI uses the reverse-engineered Protocol Buffer definitions to communicate with the dish.

Based on [starlink-rs](https://github.com/ewilken/starlink-rs) protobuf definitions.

## Contributing

Contributions welcome! Please open an issue or PR.

```bash
# Development
git clone https://github.com/danfedick/starlink-cli
cd starlink-cli
cargo build
cargo test
```

## License

MIT License - see [LICENSE](LICENSE) for details.

## Author

Dan Fedick ([@danfedick](https://github.com/danfedick))

---

*Not affiliated with SpaceX or Starlink.*
