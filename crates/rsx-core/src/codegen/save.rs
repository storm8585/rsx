use crate::Result;
use crate::codegen::{OutputLang, emit_class, emit_class_with_resources};
use crate::ir::{ClassDef, Program};
use rayon::prelude::*;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

pub fn save_program(program: &Program, out_dir: &Path) -> Result<usize> {
    let sources_root = out_dir.join("sources");

    let paths: Vec<PathBuf> = program
        .classes
        .iter()
        .map(|cls| class_file_path(&sources_root, cls))
        .collect();

    let mut dirs = HashSet::new();
    for path in &paths {
        if let Some(parent) = path.parent() {
            dirs.insert(parent);
        }
    }
    for dir in dirs {
        fs::create_dir_all(dir)?;
    }

    let mut written = 0usize;
    for (cls_chunk, path_chunk) in program.classes.chunks(256).zip(paths.chunks(256)) {
        let rendered: Vec<(&PathBuf, String)> = cls_chunk
            .par_iter()
            .zip(path_chunk.par_iter())
            .map(|(cls, path)| (path, emit_class(cls)))
            .collect();

        for (path, code) in rendered {
            fs::write(path, code)?;
            written += 1;
        }
    }

    Ok(written)
}

pub fn save_classes_chunk(classes: &[ClassDef], out_dir: &Path) -> Result<usize> {
    save_classes_chunk_with_lang(classes, out_dir, OutputLang::Java)
}

pub fn save_classes_chunk_with_lang(
    classes: &[ClassDef],
    out_dir: &Path,
    lang: OutputLang,
) -> Result<usize> {
    let empty = HashMap::new();
    save_classes_chunk_with_resources(classes, out_dir, lang, &empty)
}

pub fn save_classes_chunk_with_resources(
    classes: &[ClassDef],
    out_dir: &Path,
    lang: OutputLang,
    resources: &HashMap<u32, String>,
) -> Result<usize> {
    let sources_root = out_dir.join("sources");
    let paths: Vec<PathBuf> = classes
        .iter()
        .map(|cls| {
            let ext = if lang.is_kotlin_for(cls) {
                "kt"
            } else {
                "java"
            };
            class_file_path_ext(&sources_root, cls, ext)
        })
        .collect();

    let mut dirs = HashSet::new();
    for path in &paths {
        if let Some(parent) = path.parent() {
            dirs.insert(parent);
        }
    }
    for dir in dirs {
        fs::create_dir_all(dir)?;
    }

    let rendered: Vec<(&PathBuf, String)> = classes
        .par_iter()
        .zip(paths.par_iter())
        .map(|(cls, path)| (path, emit_class_with_resources(cls, lang, resources)))
        .collect();

    let mut written = 0usize;
    for (path, code) in rendered {
        fs::write(path, code)?;
        written += 1;
    }
    Ok(written)
}

fn class_file_path(root: &Path, cls: &ClassDef) -> PathBuf {
    class_file_path_ext(root, cls, "java")
}

fn class_file_path_ext(root: &Path, cls: &ClassDef, ext: &str) -> PathBuf {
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
    dir.join(format!("{file_stem}.{ext}"))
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
