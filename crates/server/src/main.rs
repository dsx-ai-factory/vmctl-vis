use anyhow::{Result, ensure};
use clap::Parser;
use std::{net::SocketAddr, path::PathBuf};
use vmctl_viz_server::{Config, Service, ShutdownSignals, default_registry};

#[derive(Parser)]
#[command(about = "Local vmctl launcher backend and optional browser host")]
struct Args {
    /// Stack YAML to register on this host.
    input: Option<PathBuf>,
    #[arg(long, default_value = "127.0.0.1:8787")]
    listen: SocketAddr,
    #[arg(long, default_value = "vm")]
    vm_bin: PathBuf,
    /// Override the capture worker for controlled integration tests.
    #[arg(long, hide = true)]
    capture_bin: Option<PathBuf>,
    /// Use this vmctl catalog for both discovery and stack operations.
    #[arg(long)]
    vm_state_dir: Option<PathBuf>,
    /// Register an additional manifest on this host (repeatable).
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
fn main() -> Result<()> {
    if let Some(result) = vmctl_viz_server::capture_worker() {
        return result;
    }
    let args = Args::parse();
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let result = runtime.block_on(run(args));
    runtime.shutdown_timeout(std::time::Duration::from_secs(1));
    result
}
async fn run(args: Args) -> Result<()> {
    let mut signals = ShutdownSignals::new()?;
    ensure!(
        args.listen.ip().is_loopback(),
        "this prototype binds only to loopback; use an SSH tunnel for another host"
    );
    let mut config = Config {
        vm_bin: args.vm_bin,
        capture_bin: args.capture_bin,
        vm_state_dir: args.vm_state_dir,
        stacks: args.input.into_iter().chain(args.stack).collect(),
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
    println!(
        "Development UI: http://127.0.0.1:8080/#token={token}&backend=http://{}",
        listener.local_addr()?
    );
    let shutdown = service.clone();
    tokio::spawn(async move {
        signals.wait().await;
        eprintln!("Shutting down backend; deployed VMs are left running.");
        shutdown.request_shutdown();
    });
    service.serve(listener).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn positional_stack_works_before_or_after_backend_options() {
        for argv in [
            vec![
                "server",
                "/fixture/path with spaces.yaml",
                "--vm-state-dir",
                "/state",
            ],
            vec![
                "server",
                "--vm-state-dir",
                "/state",
                "/fixture/path with spaces.yaml",
            ],
        ] {
            let args = Args::try_parse_from(argv).unwrap();
            assert_eq!(
                args.input,
                Some(PathBuf::from("/fixture/path with spaces.yaml"))
            );
            assert_eq!(args.vm_state_dir, Some(PathBuf::from("/state")));
            assert!(args.stack.is_empty());
        }
    }

    #[test]
    fn repeated_stack_flags_work_with_or_without_a_positional_stack() {
        for input in [None, Some("primary.yaml")] {
            let mut argv = vec!["server"];
            argv.extend(input);
            argv.extend(["--stack", "first.yaml", "--stack", "second.yaml"]);
            let args = Args::try_parse_from(argv).unwrap();
            assert_eq!(args.input, input.map(PathBuf::from));
            assert_eq!(
                args.stack,
                [PathBuf::from("first.yaml"), PathBuf::from("second.yaml")]
            );
        }
    }

    #[test]
    fn stack_path_is_optional_and_does_not_consume_option_values() {
        let args = Args::try_parse_from(["server", "--registry", "/registry.json"]).unwrap();
        assert!(args.input.is_none());
        assert!(args.stack.is_empty());
        assert_eq!(args.registry, Some(PathBuf::from("/registry.json")));
    }
}
