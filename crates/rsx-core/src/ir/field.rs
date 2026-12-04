use crate::ir::access::AccessFlags;
use crate::ir::types::ArgType;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FieldId(pub u32);

#[derive(Debug, Clone)]
pub enum FieldInitValue {
    Int(i64),
    Float(f64),
    String(String),
    Bool(bool),
    Null,
}

#[derive(Debug, Clone)]
pub struct FieldNode {
    pub id: FieldId,
    pub name: String,
    pub field_type: ArgType,
    pub access: AccessFlags,
    pub initial_value: Option<FieldInitValue>,
}
