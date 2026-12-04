use crate::ir::class::{ClassId, ClassNode};
use crate::ir::native::NativeLib;

#[derive(Debug, Default)]
pub struct RootIr {
    pub classes: Vec<ClassNode>,
    pub native_libs: Vec<NativeLib>,
    pub total_loaded: usize,
}

impl RootIr {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add_class(&mut self, class: ClassNode) {
        self.classes.push(class);
        self.total_loaded = self.classes.len();
    }

    pub fn add_native_lib(&mut self, lib: NativeLib) {
        self.native_libs.push(lib);
    }

    pub fn find_class(&self, full_name: &str) -> Option<&ClassNode> {
        self.classes.iter().find(|c| c.full_name == full_name)
    }

    pub fn find_class_by_id(&self, id: ClassId) -> Option<&ClassNode> {
        self.classes.iter().find(|c| c.id == id)
    }

    pub fn class_count(&self) -> usize {
        self.classes.len()
    }
}
