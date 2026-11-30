// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

use anyhow::Result;
use clap::{ArgGroup, Parser};
use std::{path::PathBuf, time::Duration};
use vmctl_vis_core::{Document, manifest, schema};
use vmctl_vis_ui::export;
#[cfg(target_os = "linux")]
mod headless;

#[derive(Clone, Copy, Debug, Default, clap::ValueEnum)]
enum DiagramTheme {
    #[default]
    Dark,
    Light,
}
#[derive(Debug, Parser)]
#[command(
    name = "vmctl-vis",
    version,
    about = "Launch, observe, and edit vmctl stacks"
)]
#[command(group(ArgGroup::new("source").args(["input","file","demo","new","scenario"])))]
struct Args {
    /// Stack YAML to edit
    input: Option<PathBuf>,
    /// Stack YAML to edit (alternative to positional path)
    #[arg(short, long)]
    file: Option<PathBuf>,
    /// Open a synthetic example stack
    #[arg(long)]
    demo: bool,
    /// Create a blank format 0.6 stack (also the default)
    #[arg(long)]
    new: bool,
    /// Run and record a desktop scenario YAML
    #[arg(long, conflicts_with_all = ["schema", "dump", "validate", "export", "export_diagram", "quit_after"])]
    scenario: Option<PathBuf>,
    /// Record a scenario on a private virtual display (Linux; requires Xvfb)
    #[arg(long, requires = "scenario")]
    scenario_headless: bool,
    /// Xvfb executable for the private scenario display
    #[arg(long, default_value = "Xvfb", requires = "scenario_headless")]
    scenario_xvfb: PathBuf,
    /// FFmpeg executable for scenario video recording
    #[arg(long, default_value = "ffmpeg", requires = "scenario")]
    scenario_ffmpeg: PathBuf,
    /// Host manifest path when a scenario uses a local copy of a remote stack
    #[arg(long, requires_all = ["scenario", "backend"])]
    scenario_backend_source: Option<PathBuf>,
    /// vm executable used for validation and the local launcher service
    #[arg(long, default_value = "vm")]
    vm_bin: PathBuf,
    /// Validation deadline, in seconds
    #[arg(long,default_value_t=20,value_parser=clap::value_parser!(u64).range(1..=300))]
    timeout: u64,
    /// Print desired topology JSON and exit
    #[arg(long,conflicts_with_all=["schema","validate","export"])]
    dump: bool,
    /// Print the full JSON Schema derived from the Rust types
    #[arg(long,conflicts_with_all=["validate","export"])]
    schema: bool,
    /// Validate with vmctl and exit without opening a window
    #[arg(long, conflicts_with = "export")]
    validate: bool,
    /// Validate and export to a new file, then exit
    #[arg(long)]
    export: Option<PathBuf>,
    /// Export a diagram (.svg, .png, .mmd, or .mermaid) without opening a window
    #[arg(long, conflicts_with_all = ["schema", "dump", "validate", "export"])]
    export_diagram: Option<PathBuf>,
    /// Diagram color theme (SVG/PNG only)
    #[arg(long, value_enum, default_value = "dark", requires = "export_diagram")]
    diagram_theme: DiagramTheme,
    /// PNG pixels per diagram point, from 0.25 to 4
    #[arg(long, default_value_t = 2.0, requires = "export_diagram")]
    png_scale: f32,
    /// Renderer smoke-test deadline
    #[arg(long, hide = true)]
    quit_after: Option<u64>,
    /// Retained for compatibility; the app always opens in the editor.
    #[arg(long, hide = true)]
    editor: bool,
    /// Connect to an existing launcher backend instead of starting one.
    #[arg(long)]
    backend: Option<String>,
    /// Optional connection token printed by the backend.
    #[arg(long, requires = "backend")]
    backend_token: Option<String>,
}
fn main() -> std::process::ExitCode {
    let result = vmctl_vis_server::capture_worker().unwrap_or_else(|| run(Args::parse()));
    match result {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("vmctl-vis: {e:#}");
            std::process::ExitCode::FAILURE
        }
    }
}
fn run(args: Args) -> Result<()> {
    if args.scenario_headless && std::env::var_os("VMCTL_VIS_HEADLESS_CHILD").is_none() {
        #[cfg(target_os = "linux")]
        return headless::run(args.scenario.as_ref().unwrap(), &args.scenario_xvfb);
        #[cfg(not(target_os = "linux"))]
        anyhow::bail!("Headless scenario recording requires Linux and Xvfb");
    }
    #[cfg(feature = "profile")]
    let _profile = vmctl_vis_ui::start_performance_capture()?;
    if args.schema {
        serde_json::to_writer_pretty(std::io::stdout().lock(), &schema::json_schema())?;
        println!();
        return Ok(());
    }
    let mut scenario = args
        .scenario
        .as_ref()
        .map(|path| vmctl_vis_scenario::native::Launch::load(path, args.scenario_ffmpeg.clone()))
        .transpose()?;
    if let Some(source) = args.scenario_backend_source {
        scenario
            .as_mut()
            .expect("clap requires a scenario")
            .set_backend_source(source)?;
    }
    let outcome = scenario.as_ref().map(|s| s.outcome());
    let doc = if let Some(scenario) = &mut scenario {
        scenario.take_document()
    } else if let Some(path) = args.file.or(args.input) {
        Document::load(&path)?
    } else if args.demo {
        vmctl_vis_core::demo()?
    } else {
        Document::new(schema::StackConfig::default(), std::env::current_dir()?)
    };
    if args.dump {
        serde_json::to_writer_pretty(std::io::stdout().lock(), &manifest::topology(&doc))?;
        println!();
        return Ok(());
    }
    if let Some(path) = args.export_diagram {
        export::write(
            &manifest::topology(&doc),
            &path,
            export::Options {
                dark: matches!(args.diagram_theme, DiagramTheme::Dark),
                png_scale: args.png_scale,
            },
        )?;
        println!("Exported diagram {}", path.display());
        return Ok(());
    }
    let deadline = Duration::from_secs(args.timeout);
    if args.validate || args.export.is_some() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        rt.block_on(async {
            if let Some(path) = args.export {
                let path = doc
                    .export_job()
                    .export(&path, &args.vm_bin, deadline)
                    .await?;
                println!("Exported {} (vmctl validation passed)", path.display());
            } else {
                doc.export_job().validate(&args.vm_bin, deadline).await?;
                println!("vmctl validation passed");
            }
            Ok(())
        })
    } else {
        let signal_runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()?;
        let mut signals = {
            let _entered = signal_runtime.enter();
            vmctl_vis_server::ShutdownSignals::new()?
        };
        let mut embedded = None;
        let mut lifecycle = vmctl_vis_ui::NativeLifecycle::default();
        let connection = if let Some(url) = args.backend {
            (url, args.backend_token.unwrap_or_default())
        } else {
            let backend = vmctl_vis_server::Embedded::start(vmctl_vis_server::Config {
                vm_bin: args.vm_bin.clone(),
                stacks: doc.source.iter().cloned().collect(),
                ..Default::default()
            })?;
            let service = backend.service();
            lifecycle.prepare_close = Box::new(move || service.prepare_close());
            let service = backend.service();
            lifecycle.cancel_close = Box::new(move || service.cancel_close());
            let connection = (backend.url.clone(), backend.token.clone());
            embedded = Some(backend);
            connection
        };
        let exit_requested = lifecycle.exit_requested.clone();
        let service = embedded.as_ref().map(|backend| backend.service());
        signal_runtime.spawn(async move {
            signals.wait().await;
            eprintln!("Closing desktop; deployed VMs are left running.");
            if let Some(service) = service {
                service.request_shutdown();
            }
            exit_requested.store(true, std::sync::atomic::Ordering::Release);
        });
        let result = vmctl_vis_ui::run(
            doc,
            args.vm_bin,
            deadline,
            args.quit_after.map(Duration::from_secs),
            connection,
            lifecycle,
            scenario.map(|s| s.into_options()).transpose()?,
        );
        drop(embedded);
        signal_runtime.shutdown_timeout(Duration::from_secs(1));
        result?;
        if let Some(outcome) = outcome {
            outcome
                .lock()
                .unwrap()
                .take()
                .unwrap_or_else(|| Err("Scenario did not finish".into()))
                .map_err(anyhow::Error::msg)?;
        }
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn version_uses_the_public_binary_name() {
        use clap::CommandFactory;
        assert_eq!(
            Args::command().render_version(),
            format!("vmctl-vis {}\n", env!("CARGO_PKG_VERSION"))
        );
    }

    #[test]
    fn backend_token_is_optional() {
        let args = Args::try_parse_from(["vis", "--backend", "http://localhost:8787"]).unwrap();
        assert!(args.backend_token.is_none());
        let args = Args::try_parse_from([
            "vis",
            "--backend",
            "http://localhost:8787",
            "--backend-token",
            "test-token",
        ])
        .unwrap();
        assert_eq!(args.backend_token.as_deref(), Some("test-token"));
        assert!(Args::try_parse_from(["vis", "--backend-token", "test-token"]).is_err());
    }

    #[test]
    fn private_display_requires_a_scenario() {
        assert!(Args::try_parse_from(["vis", "--scenario-headless"]).is_err());
        assert!(Args::try_parse_from(["vis", "--scenario-xvfb", "Xvfb"]).is_err());
        assert!(
            Args::try_parse_from([
                "vis",
                "--scenario",
                "demo.yaml",
                "--scenario-headless",
                "--scenario-xvfb",
                "/opt/Xvfb"
            ])
            .is_ok()
        );
    }
    #[test]
    fn removed_live_options_are_rejected() {
        for flag in ["--capture", "--pcap", "--stack", "--state-dir", "--poll"] {
            assert!(Args::try_parse_from(["vmctl-vis", "--demo", flag, "test"]).is_err());
        }
    }
    #[test]
    fn sources_are_exclusive() {
        assert!(Args::try_parse_from(["vmctl-vis", "stack.yaml", "--demo"]).is_err());
        assert!(Args::try_parse_from(["vmctl-vis"]).is_ok());
    }
    #[test]
    fn diagram_export_is_a_separate_headless_mode() {
        assert!(
            Args::try_parse_from([
                "vmctl-vis",
                "--demo",
                "--export-diagram",
                "out.svg",
                "--diagram-theme",
                "light"
            ])
            .is_ok()
        );
        for flag in ["--dump", "--schema", "--validate"] {
            assert!(
                Args::try_parse_from(["vmctl-vis", "--export-diagram", "out.svg", flag]).is_err()
            );
        }
        assert!(
            Args::try_parse_from([
                "vmctl-vis",
                "--export-diagram",
                "out.png",
                "--export",
                "out.yaml"
            ])
            .is_err()
        );
        assert!(Args::try_parse_from(["vmctl-vis", "--png-scale", "3"]).is_err());
    }
}
