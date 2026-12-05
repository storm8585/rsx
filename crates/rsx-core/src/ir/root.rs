use crate::ir::class::{ClassDef, ClassId};
use crate::ir::native::{JniBinding, NativeLib, NativeSymbol, jni_symbol_base};
use std::collections::HashMap;

#[derive(Debug, Default)]
pub struct Program {
    pub classes: Vec<ClassDef>,
    pub native_libs: Vec<NativeLib>,
    pub resources: HashMap<u32, String>,
}

impl Program {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add_class(&mut self, class: ClassDef) {
        self.classes.push(class);
    }

    pub fn add_native_lib(&mut self, lib: NativeLib) {
        self.native_libs.push(lib);
    }

    pub fn class(&self, full_name: &str) -> Option<&ClassDef> {
        self.classes.iter().find(|c| c.full_name == full_name)
    }

    pub fn class_by_id(&self, id: ClassId) -> Option<&ClassDef> {
        self.classes.iter().find(|c| c.id == id)
    }

    pub fn resolve_jni_bindings(&self) -> Vec<JniBinding> {
        if self.native_libs.is_empty() {
            return Vec::new();
        }
        let mut export_index: HashMap<&str, Vec<(&str, &NativeSymbol)>> = HashMap::new();
        for lib in &self.native_libs {
            for sym in lib.jni_exports() {
                let base_key = sym.name.split("__").next().unwrap_or(sym.name.as_str());
                export_index
                    .entry(base_key)
                    .or_default()
                    .push((lib.name.as_str(), sym));
            }
        }
        if export_index.is_empty() {
            return Vec::new();
        }

        let mut bindings = Vec::new();
        for cls in &self.classes {
            for method in &cls.methods {
                if !method.modifiers.is_native() {
                    continue;
                }
                let base = jni_symbol_base(&cls.full_name, &method.name);
                if let Some(matches) = export_index.get(base.as_str()) {
                    for &(lib_name, sym) in matches {
                        bindings.push(JniBinding {
                            class_name: cls.full_name.clone(),
                            method_name: method.name.clone(),
                            signature: method.signature.clone(),
                            lib_name: lib_name.to_string(),
                            symbol_name: sym.name.clone(),
                            address: sym.address,
                        });
                    }
                }
            }
        }
        bindings
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::access::Modifiers;
    use crate::ir::method::{MethodDef, MethodId};
    use crate::ir::native::{NativeArch, NativeSymbol};

    #[test]
    fn matches_native_method_to_elf_export() {
        let mut program = Program::new();
        let mut cls = ClassDef::new(ClassId(0), "com.example.Main".into(), Modifiers::PUBLIC);
        cls.methods.push(MethodDef::new(
            MethodId(0),
            "init_core".into(),
            Modifiers::PUBLIC | Modifiers::STATIC | Modifiers::NATIVE,
        ));
        program.add_class(cls);

        program.add_native_lib(NativeLib {
            name: "libnative.so".into(),
            arch: NativeArch::Arm64,
            is_64bit: true,
            entry_point: 0x1000,
            sections: Vec::new(),
            symbols: vec![NativeSymbol {
                name: "Java_com_example_Main_init_1core".into(),
                address: 0x2400,
                size: 0x80,
                is_function: true,
                is_exported: true,
            }],
        });

        let bindings = program.resolve_jni_bindings();
        assert_eq!(bindings.len(), 1);
        assert_eq!(bindings[0].symbol_name, "Java_com_example_Main_init_1core");
        assert_eq!(bindings[0].address, 0x2400);
    }
}
