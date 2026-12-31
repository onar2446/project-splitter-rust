mod core;
mod ui;

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use ui::{Console, Tone};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const MIB: u64 = 1024 * 1024;

#[derive(Parser)]
#[command(
    name = "project-splitter",
    version,
    about = "Prepare split project ZIPs with a smooth folder browser",
    after_help = "Run without arguments for the interactive menu.\nUpload ALL parts + manifest.json to GitHub Releases, not as repository source.\nReview files for secrets; filename filters are not a secret scanner.\nColors turn off for redirected output, TERM=dumb, or NO_COLOR."
)]
struct Cli {
    #[command(subcommand)]
    action: Option<Action>,
}

#[derive(Subcommand)]
pub enum Action {
    /// Filter, ZIP and split a project without modifying its source
    Pack {
        project: PathBuf,
        /// New output directory OUTSIDE the source project; never overwrites
        #[arg(short, long)]
        output: PathBuf,
        /// Maximum part size in MiB
        #[arg(long, default_value_t = 49, value_parser = clap::value_parser!(u64).range(1..))]
        part_mib: u64,
        /// Additional project-relative glob, / separators; repeatable
        #[arg(long)]
        exclude: Vec<String>,
        /// 0=no compression, 1=fast, 9=smallest
        #[arg(long, default_value_t = 6, value_parser = clap::value_parser!(u32).range(0..=9))]
        compression: u32,
    },
    /// Show selected file count and size without writing anything
    Preview {
        project: PathBuf,
        /// List every selected file and its size
        #[arg(long)]
        list: bool,
        /// Additional project-relative glob, / separators; repeatable
        #[arg(long)]
        exclude: Vec<String>,
    },
    /// Check all part sizes and SHA-256 checksums without rebuilding
    Verify { manifest: PathBuf },
    /// Verify parts and rebuild a ZIP without extracting or overwriting files
    Join {
        manifest: PathBuf,
        #[arg(short, long)]
        output: PathBuf,
    },
}

fn display_path(path: &Path) -> String {
    // File names may contain terminal controls; never pass them through as ANSI.
    path.to_string_lossy()
        .chars()
        .map(|c| if c.is_control() { '?' } else { c })
        .collect()
}

pub fn run_action(action: Action, console: &Console) -> Result<()> {
    core::check_cancelled()?;
    match action {
        Action::Pack {
            project,
            output,
            part_mib,
            exclude,
            compression,
        } => {
            let part_bytes = part_mib
                .checked_mul(MIB)
                .context("Part size is too large")?;
            if part_bytes == 0 {
                bail!("Part size must be positive");
            }
            console.line(
                "Packing project; large files may take a while...",
                Tone::Info,
            )?;
            let report = core::pack(&core::PackOptions {
                project,
                output: output.clone(),
                part_bytes,
                excludes: exclude,
                compression,
            })?;
            console.line(&report.mode, Tone::Muted)?;
            let size: u64 = report.manifest.parts.iter().map(|p| p.size).sum();
            console.line(
                &format!(
                    "Packed {} files into {} part(s), {}: {}",
                    report.manifest.files,
                    report.manifest.parts.len(),
                    core::human_size(size),
                    display_path(&output)
                ),
                Tone::Success,
            )?;
            console.line(
                "Review for secrets. Upload ALL parts + manifest.json to a GitHub Release.",
                Tone::Warning,
            )?;
            console.line(
                "Chunks are not a source checkout; use Git / Git LFS for repository files.",
                Tone::Muted,
            )?;
        }
        Action::Preview {
            project,
            exclude,
            list,
        } => {
            let project = core::inspect(&project, &exclude)?;
            console.line(&project.mode, Tone::Muted)?;
            let mut bytes = 0_u64;
            for relative in &project.files {
                core::check_cancelled()?;
                let size = project.root.join(relative).metadata()?.len();
                bytes = bytes
                    .checked_add(size)
                    .context("Selected size exceeds supported range")?;
                if list {
                    console.line(
                        &format!("{:>12}  {}", core::human_size(size), display_path(relative)),
                        Tone::Info,
                    )?;
                }
            }
            console.line(
                &format!(
                    "Selected {} files, {} before compression. Nothing written.",
                    project.files.len(),
                    core::human_size(bytes)
                ),
                Tone::Success,
            )?;
            console.line("Review this selection for secrets before packing; filenames alone cannot detect them.", Tone::Warning)?;
        }
        Action::Verify { manifest } => {
            let report = core::verify(&manifest)?;
            console.line(
                &format!(
                    "Verified {} part(s), {}. All SHA-256 checksums match.",
                    report.parts,
                    core::human_size(report.bytes)
                ),
                Tone::Success,
            )?;
        }
        Action::Join { manifest, output } => {
            core::join(&manifest, &output)?;
            console.line(
                &format!("Verified and rebuilt: {}", display_path(&output)),
                Tone::Success,
            )?;
        }
    }
    Ok(())
}

fn main() {
    let cli = Cli::parse();
    let result = ctrlc::set_handler(core::cancel)
        .context("Could not install cancellation handler")
        .and_then(|()| {
            core::reset_cancelled();
            let console = Console::new();
            match cli.action {
                Some(action) => run_action(action, &console),
                None => ui::interactive(&console),
            }
        });
    if let Err(error) = result {
        let cancelled = core::is_cancelled();
        let message = if cancelled {
            "Cancelled; incomplete output removed.".to_owned()
        } else {
            format!("Error: {error:#}")
        };
        let message: String = message
            .chars()
            .map(|c| if c.is_control() && c != '\n' { '?' } else { c })
            .collect();
        if std::io::stderr().is_terminal()
            && std::env::var_os("NO_COLOR").is_none()
            && std::env::var("TERM").as_deref() != Ok("dumb")
        {
            eprintln!("\x1b[1;31m{message}\x1b[0m");
        } else {
            eprintln!("{message}");
        }
        std::process::exit(if cancelled { 130 } else { 1 });
    }
}
