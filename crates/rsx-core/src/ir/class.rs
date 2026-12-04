use crate::ir::access::AccessFlags;
use crate::ir::field::FieldNode;
use crate::ir::method::MethodNode;
use crate::ir::types::ArgType;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ClassId(pub u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClassKind {
    Class,
    Interface,
    Enum,
    Annotation,
    Record,
}

#[derive(Debug)]
pub struct ClassNode {
    pub id: ClassId,
    pub full_name: String,
    pub short_name: String,
    pub package: String,
    pub source_file: Option<String>,
    pub access: AccessFlags,
    pub kind: ClassKind,
    pub super_class: Option<String>,
    pub interfaces: Vec<String>,
    pub type_parameters: Vec<ArgType>,
    pub methods: Vec<MethodNode>,
    pub fields: Vec<FieldNode>,
    pub inner_classes: Vec<ClassNode>,
    pub outer_class: Option<ClassId>,
}

impl ClassNode {
    pub fn new(id: ClassId, full_name: String, access: AccessFlags) -> Self {
        let (package, short_name) = match full_name.rsplit_once('.') {
            Some((pkg, name)) => (pkg.to_string(), name.to_string()),
            None => (String::new(), full_name.clone()),
        };

        let kind = if access.is_interface() {
            ClassKind::Interface
        } else if access.is_enum() {
            ClassKind::Enum
        } else if access.is_annotation() {
            ClassKind::Annotation
        } else {
            ClassKind::Class
        };

        Self {
            id,
            full_name,
            short_name,
            package,
            source_file: None,
            access,
            kind,
            super_class: None,
            interfaces: Vec::new(),
            type_parameters: Vec::new(),
            methods: Vec::new(),
            fields: Vec::new(),
            inner_classes: Vec::new(),
            outer_class: None,
        }
    }

    pub fn method_count(&self) -> usize {
        self.methods.len()
    }

    pub fn field_count(&self) -> usize {
        self.fields.len()
    }

    pub fn find_method(&self, name: &str) -> Option<&MethodNode> {
        self.methods.iter().find(|m| m.name == name)
    }
}
