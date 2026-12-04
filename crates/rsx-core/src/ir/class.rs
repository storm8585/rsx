use crate::ir::access::Modifiers;
use crate::ir::field::FieldDef;
use crate::ir::method::MethodDef;
use crate::ir::types::ValueType;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ClassId(pub u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClassKind {
    Class,
    Interface,
    Enum,
    Annotation,
}

#[derive(Debug)]
pub struct ClassDef {
    pub id: ClassId,
    pub full_name: String,
    pub short_name: String,
    pub package: String,
    pub source_file: Option<String>,
    pub modifiers: Modifiers,
    pub kind: ClassKind,
    pub super_class: Option<String>,
    pub interfaces: Vec<String>,
    pub type_params: Vec<ValueType>,
    pub methods: Vec<MethodDef>,
    pub fields: Vec<FieldDef>,
    pub nested: Vec<ClassDef>,
    pub enclosing: Option<ClassId>,
}

impl ClassDef {
    pub fn new(id: ClassId, full_name: String, modifiers: Modifiers) -> Self {
        let (package, short_name) = match full_name.rsplit_once('.') {
            Some((pkg, name)) => (pkg.to_string(), name.to_string()),
            None => (String::new(), full_name.clone()),
        };

        let kind = if modifiers.is_interface() {
            ClassKind::Interface
        } else if modifiers.is_enum() {
            ClassKind::Enum
        } else if modifiers.is_annotation() {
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
            modifiers,
            kind,
            super_class: None,
            interfaces: Vec::new(),
            type_params: Vec::new(),
            methods: Vec::new(),
            fields: Vec::new(),
            nested: Vec::new(),
            enclosing: None,
        }
    }

    pub fn method(&self, name: &str) -> Option<&MethodDef> {
        self.methods.iter().find(|m| m.name == name)
    }
}
