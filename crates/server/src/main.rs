// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

use anyhow::{Result, ensure};
use clap::Parser;
use std::{net::SocketAddr, path::PathBuf};
use vmctl_vis_server::{Config, Service, ShutdownSignals};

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
    /// Register an additional manifest on this host (repeatable).
    #[arg(long)]
    stack: Vec<PathBuf>,
    /// Serve a Trunk build from this directory.
    #[arg(long)]
    dist: Option<PathBuf>,
    /// Require a generated connection token.
    #[arg(long)]
    require_token: bool,
    /// Extra browser origin allowed to access the API.
    #[arg(long)]
    allow_origin: Vec<String>,
}
fn main() -> Result<()> {
    if let Some(result) = vmctl_vis_server::capture_worker() {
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
        stacks: args.input.into_iter().chain(args.stack).collect(),
        dist: args.dist,
        token: if args.require_token {
            uuid::Uuid::new_v4().to_string()
        } else {
            String::new()
        },
        ..Config::default()
    };
    config.origins.extend(args.allow_origin);
    let token = config.token.clone();
    let service = Service::new(config)?;
    service.initialize().await?;
    let listener = tokio::net::TcpListener::bind(args.listen).await?;
    let (launcher, development) = connection_urls(listener.local_addr()?, &token);
    println!("Launcher: {launcher}");
    println!("Development UI: {development}");
    let shutdown = service.clone();
    tokio::spawn(async move {
        signals.wait().await;
        eprintln!("Shutting down backend; deployed VMs are left running.");
        shutdown.request_shutdown();
    });
    service.serve(listener).await
}

fn connection_urls(address: SocketAddr, token: &str) -> (String, String) {
    let backend = format!("http://{address}");
    if token.is_empty() {
        (
            format!("{backend}/"),
            format!("http://127.0.0.1:8080/#backend={backend}"),
        )
    } else {
        (
            format!("{backend}/#token={token}"),
            format!("http://127.0.0.1:8080/#token={token}&backend={backend}"),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn connection_token_requires_opt_in() {
        assert!(!Args::try_parse_from(["server"]).unwrap().require_token);
        assert!(
            Args::try_parse_from(["server", "--require-token"])
                .unwrap()
                .require_token
        );
    }

    #[test]
    fn connection_urls_include_token_only_when_enabled() {
        let address = "127.0.0.1:8787".parse().unwrap();
        assert_eq!(
            connection_urls(address, ""),
            (
                "http://127.0.0.1:8787/".into(),
                "http://127.0.0.1:8080/#backend=http://127.0.0.1:8787".into(),
            )
        );
        assert_eq!(
            connection_urls(address, "test-token"),
            (
                "http://127.0.0.1:8787/#token=test-token".into(),
                "http://127.0.0.1:8080/#token=test-token&backend=http://127.0.0.1:8787".into(),
            )
        );
    }

    #[test]
    fn positional_stack_works_before_or_after_backend_options() {
        for argv in [
            vec![
                "server",
                "/fixture/path with spaces.yaml",
                "--vm-bin",
                "/bin/vm",
            ],
            vec![
                "server",
                "--vm-bin",
                "/bin/vm",
                "/fixture/path with spaces.yaml",
            ],
        ] {
            let args = Args::try_parse_from(argv).unwrap();
            assert_eq!(
                args.input,
                Some(PathBuf::from("/fixture/path with spaces.yaml"))
            );
            assert_eq!(args.vm_bin, PathBuf::from("/bin/vm"));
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
        let args = Args::try_parse_from(["server", "--vm-bin", "/bin/vm"]).unwrap();
        assert!(args.input.is_none());
        assert!(args.stack.is_empty());
        assert_eq!(args.vm_bin, PathBuf::from("/bin/vm"));
    }
}
