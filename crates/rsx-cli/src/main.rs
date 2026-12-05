mod inspect;

use clap::{Parser, ValueEnum};
use inspect::{inspect_apk, inspect_dex, inspect_so, print_jni_bindings};
use rsx_core::codegen::OutputLang;
use rsx_core::ir::Program;
use std::path::PathBuf;
use tracing_subscriber::EnvFilter;

#[derive(Copy, Clone, Debug, ValueEnum)]
enum LangArg {
    Auto,
    Java,
    Kotlin,
}

impl From<LangArg> for OutputLang {
    fn from(val: LangArg) -> Self {
        match val {
            LangArg::Auto => Self::Auto,
            LangArg::Java => Self::Java,
            LangArg::Kotlin => Self::Kotlin,
        }
    }
}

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

    #[arg(short, long)]
    jobs: Option<usize>,

    #[arg(long, value_enum, default_value_t = LangArg::Auto)]
    lang: LangArg,

    #[arg(long)]
    app_only: bool,

    #[arg(short, long, action = clap::ArgAction::Count)]
    verbose: u8,
}

fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();

    let threads = cli.jobs.unwrap_or_else(|| {
        std::thread::available_parallelism()
            .map(|n| n.get().saturating_sub(1).clamp(1, 4))
            .unwrap_or(2)
    });
    let _ = rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .build_global();

    let filter = match cli.verbose {
        0 => "rsx=info",
        1 => "rsx=debug",
        _ => "rsx=trace",
    };
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::new(filter))
        .init();

    let mut combined = Program::new();
    let mut manifest_package: Option<String> = None;

    let stream_output = cli.output.is_some() && cli.dump.is_none();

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
            "apk" => {
                if let Some(pkg) = inspect_apk(path, &mut combined, cli.classes, !stream_output)?
                    && manifest_package.is_none()
                {
                    manifest_package = Some(pkg);
                }
            }
            "so" => inspect_so(path, &mut combined)?,
            "dex" => inspect_dex(path, &mut combined, cli.classes)?,
            _ => println!("unsupported input format: {}", path.display()),
        }
    }

    if cli.app_only {
        inspect::filter_app_classes(&mut combined, manifest_package.as_deref());
    }

    let lang: OutputLang = cli.lang.into();
    if let Some(out_dir) = &cli.output {
        if stream_output {
            inspect::save_to_disk_streaming(&mut combined, out_dir, lang)?;
        } else {
            inspect::save_to_disk(&combined, out_dir)?;
        }
    }

    if let Some(filter) = &cli.dump {
        inspect::dump_matching_classes(&combined, filter, lang);
    }

    print_jni_bindings(&combined);
    Ok(())
}
