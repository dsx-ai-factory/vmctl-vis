use anyhow::{Result, ensure};
use clap::Parser;
use std::{net::SocketAddr, path::PathBuf};
use vmctl_viz_server::{Config, Service, default_registry};

#[derive(Parser)]
#[command(about = "Local vmctl launcher backend and optional browser host")]
struct Args {
    #[arg(long, default_value = "127.0.0.1:8787")]
    listen: SocketAddr,
    #[arg(long, default_value = "vm")]
    vm_bin: PathBuf,
    /// Use this vmctl catalog for both discovery and stack operations.
    #[arg(long)]
    vm_state_dir: Option<PathBuf>,
    /// Register a manifest on this host (repeatable).
    #[arg(long)]
    stack: Vec<PathBuf>,
    /// Serve a Trunk build from this directory.
    #[arg(long)]
    dist: Option<PathBuf>,
    #[arg(long)]
    registry: Option<PathBuf>,
    /// Extra browser origin allowed to access the token-protected API.
    #[arg(long)]
    allow_origin: Vec<String>,
}
#[tokio::main]
async fn main() -> Result<()> {
    let args = Args::parse();
    ensure!(
        args.listen.ip().is_loopback(),
        "this prototype binds only to loopback; use an SSH tunnel for another host"
    );
    let mut config = Config {
        vm_bin: args.vm_bin,
        vm_state_dir: args.vm_state_dir,
        stacks: args.stack,
        dist: args.dist,
        registry: Some(args.registry.unwrap_or_else(default_registry)),
        ..Config::default()
    };
    config.origins.extend(args.allow_origin);
    let token = config.token.clone();
    let service = Service::new(config)?;
    service.initialize().await?;
    let listener = tokio::net::TcpListener::bind(args.listen).await?;
    println!("Launcher: http://{}/#token={token}", listener.local_addr()?);
    println!("Development UI: http://127.0.0.1:8080/#token={token}");
    let router = service.router()?;
    tokio::spawn(service.poll());
    axum::serve(listener, router)
        .with_graceful_shutdown(async {
            if let Err(error) = tokio::signal::ctrl_c().await {
                eprintln!("shutdown signal: {error}");
            }
        })
        .await?;
    Ok(())
}
