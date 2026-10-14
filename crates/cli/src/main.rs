use anyhow::Result;
use clap::{ArgGroup, Parser};
use std::{path::PathBuf, time::Duration};
use vmctl_viz_core::{Document, manifest, schema};
use vmctl_viz_vis::export;

#[derive(Clone, Copy, Debug, Default, clap::ValueEnum)]
enum DiagramTheme {
    #[default]
    Dark,
    Light,
}
#[derive(Debug, Parser)]
#[command(
    version,
    about = "Create and edit vmctl stack YAML in an egui / WebGPU topology editor"
)]
#[command(group(ArgGroup::new("source").args(["input","file","demo","new"])))]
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
    /// vm executable used only for local validation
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
}
fn main() -> std::process::ExitCode {
    match run(Args::parse()) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("vmctl-viz: {e:#}");
            std::process::ExitCode::FAILURE
        }
    }
}
fn run(args: Args) -> Result<()> {
    if args.schema {
        serde_json::to_writer_pretty(std::io::stdout().lock(), &schema::json_schema())?;
        println!();
        return Ok(());
    }
    let doc = if let Some(path) = args.file.or(args.input) {
        Document::load(&path)?
    } else if args.demo {
        vmctl_viz_core::demo()?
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
        vmctl_viz_vis::run(
            doc,
            args.vm_bin,
            deadline,
            args.quit_after.map(Duration::from_secs),
        )
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn removed_live_options_are_rejected() {
        for flag in ["--capture", "--pcap", "--stack", "--state-dir", "--poll"] {
            assert!(Args::try_parse_from(["vmctl-viz", "--demo", flag, "test"]).is_err());
        }
    }
    #[test]
    fn sources_are_exclusive() {
        assert!(Args::try_parse_from(["vmctl-viz", "stack.yaml", "--demo"]).is_err());
        assert!(Args::try_parse_from(["vmctl-viz"]).is_ok());
    }
    #[test]
    fn diagram_export_is_a_separate_headless_mode() {
        assert!(
            Args::try_parse_from([
                "vmctl-viz",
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
                Args::try_parse_from(["vmctl-viz", "--export-diagram", "out.svg", flag]).is_err()
            );
        }
        assert!(
            Args::try_parse_from([
                "vmctl-viz",
                "--export-diagram",
                "out.png",
                "--export",
                "out.yaml"
            ])
            .is_err()
        );
        assert!(Args::try_parse_from(["vmctl-viz", "--png-scale", "3"]).is_err());
    }
}
