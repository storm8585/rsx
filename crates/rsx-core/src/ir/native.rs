use serde::{Deserialize, Serialize};
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum NativeArch {
    Arm,
    Arm64,
    X86,
    X86_64,
    RiscV64,
    Unknown(u16),
}

impl fmt::Display for NativeArch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Arm => f.write_str("arm"),
            Self::Arm64 => f.write_str("aarch64"),
            Self::X86 => f.write_str("x86"),
            Self::X86_64 => f.write_str("x86_64"),
            Self::RiscV64 => f.write_str("riscv64"),
            Self::Unknown(id) => write!(f, "unknown({id:#x})"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NativeSymbol {
    pub name: String,
    pub address: u64,
    pub size: u64,
    pub is_function: bool,
    pub is_exported: bool,
}

impl NativeSymbol {
    pub fn is_jni_entry(&self) -> bool {
        self.is_exported
            && (self.name.starts_with("Java_")
                || self.name == "JNI_OnLoad"
                || self.name == "JNI_OnUnload")
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NativeSection {
    pub name: String,
    pub address: u64,
    pub offset: u64,
    pub size: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NativeLib {
    pub name: String,
    pub arch: NativeArch,
    pub is_64bit: bool,
    pub entry_point: u64,
    pub sections: Vec<NativeSection>,
    pub symbols: Vec<NativeSymbol>,
}

impl NativeLib {
    pub fn jni_exports(&self) -> impl Iterator<Item = &NativeSymbol> {
        self.symbols.iter().filter(|s| s.is_jni_entry())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JniBinding {
    pub class_name: String,
    pub method_name: String,
    pub signature: String,
    pub lib_name: String,
    pub symbol_name: String,
    pub address: u64,
}

pub fn jni_mangle_part(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '_' => out.push_str("_1"),
            ';' => out.push_str("_2"),
            '[' => out.push_str("_3"),
            '/' | '.' => out.push('_'),
            c if c.is_ascii_alphanumeric() => out.push(c),
            c => {
                use std::fmt::Write;
                let _ = write!(out, "_0{:04x}", c as u32);
            }
        }
    }
    out
}

pub fn jni_symbol_base(class_name: &str, method_name: &str) -> String {
    format!(
        "Java_{}_{}",
        jni_mangle_part(class_name),
        jni_mangle_part(method_name)
    )
}
