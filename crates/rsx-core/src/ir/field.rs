use crate::ir::access::Modifiers;
use crate::ir::types::ValueType;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FieldId(pub u32);

#[derive(Debug, Clone)]
pub enum ConstValue {
    Int(i64),
    Float(f64),
    String(String),
    Bool(bool),
    Null,
}

#[derive(Debug, Clone)]
pub struct FieldDef {
    pub id: FieldId,
    pub name: String,
    pub ty: ValueType,
    pub modifiers: Modifiers,
    pub init: Option<ConstValue>,
}
