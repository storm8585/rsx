use crate::ir::class::{ClassDef, ClassId};
use crate::ir::native::{JniBinding, NativeLib, jni_symbol_base};

#[derive(Debug, Default)]
pub struct Program {
    pub classes: Vec<ClassDef>,
    pub native_libs: Vec<NativeLib>,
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
        let mut bindings = Vec::new();
        for cls in &self.classes {
            for method in &cls.methods {
                if !method.modifiers.is_native() {
                    continue;
                }
                let base = jni_symbol_base(&cls.full_name, &method.name);
                let overloaded = format!("{base}__");
                for lib in &self.native_libs {
                    for sym in lib.jni_exports() {
                        if sym.name == base || sym.name.starts_with(&overloaded) {
                            bindings.push(JniBinding {
                                class_name: cls.full_name.clone(),
                                method_name: method.name.clone(),
                                signature: method.signature.clone(),
                                lib_name: lib.name.clone(),
                                symbol_name: sym.name.clone(),
                                address: sym.address,
                            });
                        }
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
