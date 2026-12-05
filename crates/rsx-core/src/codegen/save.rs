use crate::Result;
use crate::codegen::emit_class;
use crate::ir::{ClassDef, Program};
use rayon::prelude::*;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

pub fn save_program(program: &Program, out_dir: &Path) -> Result<usize> {
    let sources_root = out_dir.join("sources");
    let written = AtomicUsize::new(0);

    program
        .classes
        .par_iter()
        .try_for_each(|cls| -> Result<()> {
            let path = class_file_path(&sources_root, cls);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)?;
            }
            let code = emit_class(cls);
            fs::write(&path, code)?;
            written.fetch_add(1, Ordering::Relaxed);
            Ok(())
        })?;

    Ok(written.load(Ordering::Relaxed))
}

fn class_file_path(root: &Path, cls: &ClassDef) -> PathBuf {
    let mut dir = root.to_path_buf();
    if !cls.package.is_empty() {
        for part in cls.package.split('.') {
            let safe = sanitize_segment(part);
            if !safe.is_empty() {
                dir.push(safe);
            }
        }
    }
    let file_stem = sanitize_segment(&cls.short_name);
    dir.join(format!("{file_stem}.java"))
}

fn sanitize_segment(s: &str) -> String {
    let cleaned: String = s
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            _ => c,
        })
        .collect();
    if cleaned == "." || cleaned == ".." {
        "_".to_string()
    } else {
        cleaned
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{ClassId, Modifiers};

    #[test]
    fn writes_class_into_package_folders() {
        let mut prog = Program::new();
        prog.add_class(ClassDef::new(
            ClassId(0),
            "com.example.app.Main".into(),
            Modifiers::PUBLIC,
        ));

        let out = std::env::temp_dir().join("rsx_save_test");
        let _ = fs::remove_dir_all(&out);

        let count = save_program(&prog, &out).unwrap();
        assert_eq!(count, 1);

        let expected = out.join("sources/com/example/app/Main.java");
        assert!(expected.exists());
        let text = fs::read_to_string(&expected).unwrap();
        assert!(text.contains("package com.example.app;"));
        assert!(text.contains("public class Main {"));

        let _ = fs::remove_dir_all(&out);
    }
}
