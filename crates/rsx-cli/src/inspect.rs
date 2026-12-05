use rsx_apk::load_apk;
use rsx_core::codegen::{
    OutputLang, emit_class_with_resources, save_classes_chunk_with_resources, save_program,
};
use rsx_core::ir::{ClassDef, Program};
use rsx_core::pass::Pass;
use rsx_core::pass::nest_classes::NestClassesPass;
use rsx_core::pass::registry::{default_pipeline, method_pipeline};
use rsx_dex::DexFile;
use rsx_elf::parse_elf;
use std::fs;
use std::path::Path;

pub fn inspect_apk(
    path: &Path,
    combined: &mut Program,
    list_classes: bool,
    run_pipeline: bool,
) -> anyhow::Result<Option<String>> {
    let before_cls = combined.classes.len();
    let before_libs = combined.native_libs.len();
    let report = load_apk(path, combined)?;
    if run_pipeline {
        default_pipeline().run(combined)?;
    }
    let new_classes = &combined.classes[before_cls..];

    let method_count: usize = new_classes.iter().map(|c| c.methods.len()).sum();
    let block_count: usize = new_classes
        .iter()
        .flat_map(|c| &c.methods)
        .map(|m| m.blocks.len())
        .sum();
    let insn_count: usize = new_classes
        .iter()
        .flat_map(|c| &c.methods)
        .flat_map(|m| &m.blocks)
        .map(|b| b.insns.len())
        .sum();
    let native_count: usize = new_classes
        .iter()
        .flat_map(|c| &c.methods)
        .filter(|m| m.modifiers.is_native())
        .count();

    println!(
        "{}: APK entries={} dex={} so={} classes={} methods={} blocks={} insns={} native_methods={} manifest={} resources={}",
        path.display(),
        report.total_entries,
        report.dex_entries.len(),
        report.so_entries.len(),
        new_classes.len(),
        method_count,
        block_count,
        insn_count,
        native_count,
        report.has_manifest,
        report.has_resources,
    );

    for lib in &combined.native_libs[before_libs..] {
        println!(
            "  lib: {} ({}, {}) symbols={} jni_exports={}",
            lib.name,
            lib.arch,
            if lib.is_64bit { "64-bit" } else { "32-bit" },
            lib.symbols.len(),
            lib.jni_exports().count(),
        );
    }

    if list_classes {
        print_classes(new_classes);
    }
    Ok(report.manifest_package)
}

pub fn inspect_so(path: &Path, combined: &mut Program) -> anyhow::Result<()> {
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
    combined.add_native_lib(lib);
    Ok(())
}

pub fn inspect_dex(path: &Path, combined: &mut Program, list_classes: bool) -> anyhow::Result<()> {
    let data = fs::read(path)?;
    let dex = DexFile::parse(&data)?;
    let program = dex.load_program()?;
    let native_count: usize = program
        .classes
        .iter()
        .flat_map(|c| &c.methods)
        .filter(|m| m.modifiers.is_native())
        .count();
    println!(
        "{}: DEX v{} classes={} methods={} native_methods={}",
        path.display(),
        dex.version_str(),
        program.classes.len(),
        program
            .classes
            .iter()
            .map(|c| c.methods.len())
            .sum::<usize>(),
        native_count,
    );
    if list_classes {
        print_classes(&program.classes);
    }
    for cls in program.classes {
        combined.add_class(cls);
    }
    Ok(())
}

pub fn print_jni_bindings(program: &Program) {
    let bindings = program.resolve_jni_bindings();
    if bindings.is_empty() {
        return;
    }
    println!("jni bindings ({}):", bindings.len());
    for b in bindings {
        println!(
            "  {} -> {}!{} @ {:#x}",
            b.signature, b.lib_name, b.symbol_name, b.address
        );
    }
}

pub fn save_to_disk(program: &Program, out_dir: &Path) -> anyhow::Result<()> {
    let written = save_program(program, out_dir)?;
    println!(
        "saved {written} java files to {}",
        out_dir.join("sources").display()
    );
    Ok(())
}

pub fn save_to_disk_streaming(
    program: &mut Program,
    out_dir: &Path,
    lang: OutputLang,
) -> anyhow::Result<()> {
    NestClassesPass.run_program(program)?;
    let pipeline = method_pipeline();
    let mut written = 0usize;

    let resources = std::mem::take(&mut program.resources);
    for chunk in program.classes.chunks_mut(512) {
        pipeline.run_classes(chunk);
        written += save_classes_chunk_with_resources(chunk, out_dir, lang, &resources)?;
        for cls in chunk {
            prune_class_ir(cls);
        }
    }

    println!(
        "saved {written} source files to {}",
        out_dir.join("sources").display()
    );
    Ok(())
}

fn prune_class_ir(cls: &mut ClassDef) {
    for m in &mut cls.methods {
        m.blocks = Vec::new();
        m.tries = Vec::new();
        m.region = None;
    }
    for inner in &mut cls.nested {
        prune_class_ir(inner);
    }
}

pub fn dump_matching_classes(program: &Program, filter: &str, lang: OutputLang) {
    for cls in &program.classes {
        if cls.full_name.contains(filter) {
            println!(
                "{}",
                emit_class_with_resources(cls, lang, &program.resources)
            );
        }
    }
}

const LIBRARY_PREFIXES: &[&str] = &[
    "androidx.",
    "android.",
    "kotlin.",
    "kotlinx.",
    "com.google.",
    "java.",
    "javax.",
    "org.jetbrains.",
    "org.intellij.",
    "coil.",
    "coil3.",
    "okhttp3.",
    "okio.",
    "retrofit2.",
    "dagger.",
    "hilt_aggregated_deps.",
    "io.ktor.",
    "com.squareup.",
    "org.apache.",
    "org.slf4j.",
    "com.facebook.",
];

pub fn is_app_class(full_name: &str, manifest_package: Option<&str>) -> bool {
    if let Some(pkg) = manifest_package {
        return full_name == pkg
            || full_name
                .strip_prefix(pkg)
                .is_some_and(|rest| rest.starts_with('.') || rest.starts_with('$'));
    }
    !LIBRARY_PREFIXES
        .iter()
        .any(|prefix| full_name.starts_with(prefix))
}

pub fn filter_app_classes(program: &mut Program, manifest_package: Option<&str>) {
    let before = program.classes.len();
    program
        .classes
        .retain(|cls| is_app_class(&cls.full_name, manifest_package));
    let after = program.classes.len();
    if let Some(pkg) = manifest_package {
        println!("--app-only (manifest={pkg}): kept {after}/{before} classes");
    } else {
        println!("--app-only: kept {after}/{before} classes");
    }
}

fn print_classes(classes: &[ClassDef]) {
    for cls in classes {
        match &cls.super_class {
            Some(sup) => println!(
                "  {} extends {sup} ({} methods)",
                cls.full_name,
                cls.methods.len()
            ),
            None => println!("  {} ({} methods)", cls.full_name, cls.methods.len()),
        }
    }
}
