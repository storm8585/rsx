mod resources;

use resources::{parse_axml_package_name, parse_resources_arsc};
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
    pub manifest_package: Option<String>,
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

    let mut buf = Vec::new();

    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| RsxError::General(e.to_string()))?;
        let name = entry.name();

        if name == "AndroidManifest.xml" {
            report.has_manifest = true;
            buf.clear();
            let cap = (entry.size() as usize).min(4 * 1024 * 1024);
            if buf.capacity() < cap {
                buf.reserve(cap - buf.capacity());
            }
            if entry.read_to_end(&mut buf).is_ok() {
                report.manifest_package = parse_axml_package_name(&buf);
            }
            continue;
        }
        if name == "resources.arsc" {
            report.has_resources = true;
            buf.clear();
            let cap = (entry.size() as usize).min(32 * 1024 * 1024);
            if buf.capacity() < cap {
                buf.reserve(cap - buf.capacity());
            }
            entry.read_to_end(&mut buf)?;
            program.resources = parse_resources_arsc(&buf);
            continue;
        }

        if name.ends_with(".dex") && !name.contains('/') {
            let name = name.to_string();
            buf.clear();
            let cap = (entry.size() as usize).min(16 * 1024 * 1024);
            if buf.capacity() < cap {
                buf.reserve(cap - buf.capacity());
            }
            entry.read_to_end(&mut buf)?;
            let dex = DexFile::parse(&buf)?;
            let sub = dex.load_program()?;
            program.classes.extend(sub.classes);
            report.dex_entries.push(name);
            continue;
        }

        if name.starts_with("lib/") && name.ends_with(".so") {
            let name = name.to_string();
            buf.clear();
            let cap = (entry.size() as usize).min(16 * 1024 * 1024);
            if buf.capacity() < cap {
                buf.reserve(cap - buf.capacity());
            }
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

    fn build_minimal_dex_with_native() -> Vec<u8> {
        let mut buf = vec![0u8; 512];
        let w16 =
            |b: &mut [u8], off: usize, v: u16| b[off..off + 2].copy_from_slice(&v.to_le_bytes());
        let w32 =
            |b: &mut [u8], off: usize, v: u32| b[off..off + 4].copy_from_slice(&v.to_le_bytes());

        buf[0..8].copy_from_slice(b"dex\n035\0");
        w32(&mut buf, 32, 512);
        w32(&mut buf, 36, 112);
        w32(&mut buf, 40, 0x1234_5678);
        w32(&mut buf, 56, 4); // string_ids
        w32(&mut buf, 60, 112);
        w32(&mut buf, 64, 3); // type_ids
        w32(&mut buf, 68, 128);
        w32(&mut buf, 72, 1); // proto_ids
        w32(&mut buf, 76, 140);
        w32(&mut buf, 88, 1); // method_ids
        w32(&mut buf, 92, 152);
        w32(&mut buf, 96, 1); // class_defs
        w32(&mut buf, 100, 160);

        let strs: [&[u8]; 4] = [b"Lcom/example/Main;", b"Ljava/lang/Object;", b"V", b"ping"];
        let mut cur = 220usize;
        for (i, s) in strs.iter().enumerate() {
            w32(&mut buf, 112 + i * 4, cur as u32);
            buf[cur] = s.len() as u8;
            buf[cur + 1..cur + 1 + s.len()].copy_from_slice(s);
            buf[cur + 1 + s.len()] = 0;
            cur += s.len() + 2;
        }

        w32(&mut buf, 128, 0);
        w32(&mut buf, 132, 1);
        w32(&mut buf, 136, 2);

        w32(&mut buf, 140, 2);
        w32(&mut buf, 144, 2);
        w32(&mut buf, 148, 0);

        w16(&mut buf, 152, 0);
        w16(&mut buf, 154, 0);
        w32(&mut buf, 156, 3);

        let class_data_off = 320usize;
        w32(&mut buf, 160, 0);
        w32(&mut buf, 164, 0x0001);
        w32(&mut buf, 168, 1);
        w32(&mut buf, 176, 0xffff_ffff);
        w32(&mut buf, 184, class_data_off as u32);

        // 0 static, 0 instance, 1 direct, 0 virtual; method_idx_diff=0, flags=0x0109 (public static native), code_off=0
        buf[class_data_off..class_data_off + 7].copy_from_slice(&[0, 0, 1, 0, 0, 0x89, 0x02]);
        buf
    }

    fn build_minimal_elf64_jni() -> Vec<u8> {
        let mut buf = vec![0u8; 512];
        let w16 =
            |b: &mut [u8], off: usize, v: u16| b[off..off + 2].copy_from_slice(&v.to_le_bytes());
        let w32 =
            |b: &mut [u8], off: usize, v: u32| b[off..off + 4].copy_from_slice(&v.to_le_bytes());
        let w64 =
            |b: &mut [u8], off: usize, v: u64| b[off..off + 8].copy_from_slice(&v.to_le_bytes());

        buf[0..4].copy_from_slice(b"\x7fELF");
        buf[4] = 2;
        buf[5] = 1;
        buf[6] = 1;
        w16(&mut buf, 16, 3);
        w16(&mut buf, 18, 183); // AArch64
        w32(&mut buf, 20, 1);
        w64(&mut buf, 40, 256); // e_shoff
        w16(&mut buf, 58, 64);
        w16(&mut buf, 60, 3);
        w16(&mut buf, 62, 1);

        let strtab_off = 64usize;
        let sym_name = b"\0Java_com_example_Main_ping\0";
        buf[strtab_off..strtab_off + sym_name.len()].copy_from_slice(sym_name);

        let symtab_off = 128usize;
        w32(&mut buf, symtab_off, 1);
        buf[symtab_off + 4] = (1 << 4) | 2; // STB_GLOBAL | STT_FUNC
        w16(&mut buf, symtab_off + 6, 1);
        w64(&mut buf, symtab_off + 8, 0x4000);
        w64(&mut buf, symtab_off + 16, 0x20);

        let sh1 = 256 + 64;
        w32(&mut buf, sh1 + 4, 3); // SHT_STRTAB
        w64(&mut buf, sh1 + 24, strtab_off as u64);
        w64(&mut buf, sh1 + 32, 64);

        let sh2 = 256 + 128;
        w32(&mut buf, sh2 + 4, 11); // SHT_DYNSYM
        w64(&mut buf, sh2 + 24, symtab_off as u64);
        w64(&mut buf, sh2 + 32, 24);
        w32(&mut buf, sh2 + 40, 1);
        w64(&mut buf, sh2 + 56, 24);
        buf
    }

    #[test]
    fn end_to_end_apk_with_dex_and_jni_elf() {
        let dex_bytes = build_minimal_dex_with_native();
        let elf_bytes = build_minimal_elf64_jni();

        let mut zip_buf = Vec::new();
        {
            let mut zw = ZipWriter::new(Cursor::new(&mut zip_buf));
            zw.start_file("AndroidManifest.xml", SimpleFileOptions::default())
                .unwrap();
            zw.start_file("classes.dex", SimpleFileOptions::default())
                .unwrap();
            std::io::Write::write_all(&mut zw, &dex_bytes).unwrap();
            zw.start_file("lib/arm64-v8a/libnative.so", SimpleFileOptions::default())
                .unwrap();
            std::io::Write::write_all(&mut zw, &elf_bytes).unwrap();
            zw.finish().unwrap();
        }

        let apk_path = std::env::temp_dir().join("rsx_e2e_apk_test.apk");
        std::fs::write(&apk_path, &zip_buf).unwrap();
        let mut prog = Program::new();
        let report = load_apk(&apk_path, &mut prog).unwrap();
        let _ = std::fs::remove_file(&apk_path);

        assert!(report.has_manifest);
        assert_eq!(report.dex_entries, vec!["classes.dex"]);
        assert_eq!(report.so_entries, vec!["lib/arm64-v8a/libnative.so"]);

        rsx_core::pass::registry::default_pipeline()
            .run(&mut prog)
            .unwrap();
        let bindings = prog.resolve_jni_bindings();
        assert_eq!(bindings.len(), 1);
        assert_eq!(bindings[0].symbol_name, "Java_com_example_Main_ping");
        assert_eq!(bindings[0].address, 0x4000);

        let java = rsx_core::codegen::emit_class(&prog.classes[0]);
        assert!(java.contains("public class Main {"));
        assert!(java.contains("public static native void ping();"));
    }
}
