mod inspect;

use clap::Parser;
use inspect::{inspect_apk, inspect_dex, inspect_so, print_jni_bindings};
use rsx_core::ir::Program;
use std::path::PathBuf;
use tracing_subscriber::EnvFilter;

#[derive(Parser, Debug)]
#[command(
    name = "rsx",
    version,
    about = "DEX and native ELF analyzer/decompiler"
)]
struct Cli {
    #[arg(required = true)]
    input: Vec<PathBuf>,

    #[arg(short, long)]
    classes: bool,

    #[arg(short, long)]
    output: Option<PathBuf>,

    #[arg(long)]
    dump: Option<String>,

    #[arg(short, long, action = clap::ArgAction::Count)]
    verbose: u8,
}

fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();

    let filter = match cli.verbose {
        0 => "rsx=info",
        1 => "rsx=debug",
        _ => "rsx=trace",
    };
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::new(filter))
        .init();

    let mut combined = Program::new();

    for path in &cli.input {
        if !path.exists() {
            anyhow::bail!("file not found: {}", path.display());
        }

        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();

        match ext.as_str() {
            "apk" => inspect_apk(path, &mut combined, cli.classes)?,
            "so" => inspect_so(path, &mut combined)?,
            "dex" => inspect_dex(path, &mut combined, cli.classes)?,
            _ => println!("unsupported input format: {}", path.display()),
        }
    }

    if let Some(out_dir) = &cli.output {
        inspect::save_to_disk(&combined, out_dir)?;
    }

    if let Some(filter) = &cli.dump {
        inspect::dump_matching_classes(&combined, filter);
    }

    print_jni_bindings(&combined);
    Ok(())
}
