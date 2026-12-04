use clap::{Parser, ValueEnum};
use rsx_dex::DexFile;
use rsx_elf::parse_elf;
use std::fs;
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

    #[arg(short, long, default_value = "rsx-output")]
    output: PathBuf,

    #[arg(short, long, default_value = "auto")]
    mode: DecompileMode,

    #[arg(short = 'j', long, default_value = "0")]
    threads: usize,

    #[arg(short, long, action = clap::ArgAction::Count)]
    verbose: u8,

    #[arg(long)]
    list_classes: bool,
}

#[derive(Debug, Clone, ValueEnum)]
enum DecompileMode {
    Auto,
    Restructure,
    Simple,
    Fallback,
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
            "so" => {
                let data = fs::read(path)?;
                let name = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("unknown.so");
                let lib = parse_elf(name, &data)?;
                println!(
                    "{}: {} ({}) entry={:#x} sections={} symbols={} jni_exports={}",
                    lib.name,
                    lib.arch,
                    if lib.is_64bit { "64-bit" } else { "32-bit" },
                    lib.entry_point,
                    lib.sections.len(),
                    lib.symbols.len(),
                    lib.jni_exports().count(),
                );
                for sym in lib.jni_exports() {
                    println!(
                        "  jni: {} @ {:#x} (size={})",
                        sym.name, sym.address, sym.size
                    );
                }
            }
            "dex" => {
                let data = fs::read(path)?;
                let dex = DexFile::parse(&data)?;
                println!(
                    "{}: DEX v{} strings={} types={} methods={} classes={}",
                    path.display(),
                    dex.version_str(),
                    dex.header.string_ids_size,
                    dex.header.type_ids_size,
                    dex.header.method_ids_size,
                    dex.header.class_defs_size,
                );
            }
            _ => {
                println!("unsupported input format: {}", path.display());
            }
        }
    }

    Ok(())
}
