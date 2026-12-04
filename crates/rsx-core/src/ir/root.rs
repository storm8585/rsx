use crate::ir::class::{ClassDef, ClassId};
use crate::ir::native::NativeLib;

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
}
