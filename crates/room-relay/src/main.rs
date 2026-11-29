//! Standalone self-hostable `resonance-room-relay` binary (`H2.3`).

use std::net::SocketAddr;

use resonance_room_relay::{RelayConfig, spawn_relay};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    env_logger::init();
    let raw_addr =
        std::env::var("RESONANCE_RELAY_ADDR").unwrap_or_else(|_| "0.0.0.0:8787".to_owned());
    let addr: SocketAddr = raw_addr
        .parse()
        .map_err(|err| format!("invalid RESONANCE_RELAY_ADDR '{raw_addr}': {err}"))?;

    let handle = spawn_relay(addr, RelayConfig::default()).await?;
    log::info!("resonance-room-relay listening on {}", handle.addr());
    if let Err(err) = tokio::signal::ctrl_c().await {
        log::warn!("failed waiting for Ctrl-C signal: {err}");
    }
    handle.shutdown();
    Ok(())
}
