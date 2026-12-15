# Mochi

Lightweight, open-source peer-to-peer LAN tunneling app built with **Rust** and **egui** for playing co-op games (like Stardew Valley) over the internet without Steam or port forwarding.

- **Website & Download:** https://omrcooking.github.io/mochi/
- **Releases:** https://github.com/omrcooking/mochi/releases

## Architecture

- **`MochiNetwork.dll`** (`mochi_network`): P2P UDP tunnel, RFC 5389 STUN discovery, NAT hole punching, `ChaCha20Poly1305` authenticated encryption, ping/RTT measurement, and local UDP proxy.
- **`Nochi.exe`** (`nochi_app`): Native `eframe`/`egui` desktop UI that dynamically loads `MochiNetwork.dll`.

## Quick Start

1. Download `Mochi-Windows.zip` (or both `Nochi.exe` and `MochiNetwork.dll` into the same folder).
2. **Host:** Open `Nochi.exe`, click **Create Room**, share the `MOCHI1:...` invite code, and host your game.
3. **Friend:** Open `Nochi.exe`, go to **Join Room**, paste the invite code, and connect to `127.0.0.1` in your game.

## Build from Source

```powershell
cargo build --release --workspace
```

Outputs `target/release/Nochi.exe` and `target/release/MochiNetwork.dll`.
