use anyhow::{Context, Result};
use sietch_relay::{serve, Config};
#[tokio::main]
async fn main() -> Result<()> {
    let mut listen = std::env::var("SIETCH_RELAY_LISTEN").unwrap_or_else(|_| "0.0.0.0:8787".into());
    let mut config = Config {
        secret: std::env::var("SIETCH_RELAY_SECRET").ok(),
        ..Config::default()
    };
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let value = args.next().context("missing argument value")?;
        match arg.as_str() {
            "--listen" => listen = value,
            "--auth-secret" => config.secret = Some(value),
            "--max-daemons" => config.max_daemons = value.parse()?,
            "--max-sessions-per-daemon" => config.max_sessions = value.parse()?,
            _ => anyhow::bail!("unknown relay option"),
        }
    }
    config.secret = config.secret.filter(|v| !v.is_empty());
    if config.secret.is_none() {
        eprintln!("WARNING: open relay, anyone can register a daemon. Set --auth-secret or SIETCH_RELAY_SECRET to restrict registration.");
    }
    let listener = tokio::net::TcpListener::bind(listen).await?;
    println!("sietch-relay listening at {}", listener.local_addr()?);
    serve(listener, config).await?;
    Ok(())
}
