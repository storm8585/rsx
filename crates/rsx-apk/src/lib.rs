use rsx_core::ir::Program;
use rsx_core::{Result, RsxError};
use rsx_dex::DexFile;
use rsx_elf::parse_elf;
use std::fs::File;
use std::io::{BufReader, Read};
use std::path::Path;
use zip::ZipArchive;

#[derive(Debug, Default)]
pub struct ApkReport {
    pub dex_entries: Vec<String>,
    pub so_entries: Vec<String>,
    pub has_manifest: bool,
    pub has_resources: bool,
    pub total_entries: usize,
}

pub fn load_apk(path: &Path, program: &mut Program) -> Result<ApkReport> {
    let file = File::open(path)?;
    let mut archive =
        ZipArchive::new(BufReader::new(file)).map_err(|e| RsxError::General(e.to_string()))?;

    let mut report = ApkReport {
        total_entries: archive.len(),
        ..ApkReport::default()
    };

    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| RsxError::General(e.to_string()))?;
        let name = entry.name().to_string();

        if name == "AndroidManifest.xml" {
            report.has_manifest = true;
            continue;
        }
        if name == "resources.arsc" {
            report.has_resources = true;
            continue;
        }

        if name.ends_with(".dex") && !name.contains('/') {
            let mut buf = Vec::with_capacity((entry.size() as usize).min(16 * 1024 * 1024));
            entry.read_to_end(&mut buf)?;
            let dex = DexFile::parse(&buf)?;
            let sub = dex.load_program()?;
            for cls in sub.classes {
                program.add_class(cls);
            }
            report.dex_entries.push(name);
            continue;
        }

        if name.starts_with("lib/") && name.ends_with(".so") {
            let mut buf = Vec::with_capacity((entry.size() as usize).min(16 * 1024 * 1024));
            entry.read_to_end(&mut buf)?;
            let lib = parse_elf(&name, &buf)?;
            program.add_native_lib(lib);
            report.so_entries.push(name);
        }
    }

    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    use zip::ZipWriter;
    use zip::write::SimpleFileOptions;

    #[test]
    fn reject_invalid_zip() {
        let dir = std::env::temp_dir().join("rsx_bad_apk_test.apk");
        std::fs::write(&dir, b"not a zip").unwrap();
        let mut prog = Program::new();
        let err = load_apk(&dir, &mut prog).unwrap_err();
        let _ = std::fs::remove_file(&dir);
        assert!(matches!(err, RsxError::General(_)));
    }

    #[test]
    fn parse_empty_zip_archive() {
        let mut buf = Vec::new();
        {
            let mut zw = ZipWriter::new(Cursor::new(&mut buf));
            zw.start_file("AndroidManifest.xml", SimpleFileOptions::default())
                .unwrap();
            zw.finish().unwrap();
        }
        let dir = std::env::temp_dir().join("rsx_empty_apk_test.apk");
        std::fs::write(&dir, &buf).unwrap();
        let mut prog = Program::new();
        let report = load_apk(&dir, &mut prog).unwrap();
        let _ = std::fs::remove_file(&dir);
        assert!(report.has_manifest);
        assert_eq!(report.total_entries, 1);
    }
}
