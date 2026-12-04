use serde::{Deserialize, Serialize};
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Primitive {
    Bool,
    Byte,
    Char,
    Short,
    Int,
    Float,
    Long,
    Double,
    Void,
}

impl Primitive {
    pub fn descriptor(self) -> &'static str {
        match self {
            Self::Bool => "Z",
            Self::Byte => "B",
            Self::Char => "C",
            Self::Short => "S",
            Self::Int => "I",
            Self::Float => "F",
            Self::Long => "J",
            Self::Double => "D",
            Self::Void => "V",
        }
    }

    pub fn keyword(self) -> &'static str {
        match self {
            Self::Bool => "boolean",
            Self::Byte => "byte",
            Self::Char => "char",
            Self::Short => "short",
            Self::Int => "int",
            Self::Float => "float",
            Self::Long => "long",
            Self::Double => "double",
            Self::Void => "void",
        }
    }

    pub fn is_wide(self) -> bool {
        matches!(self, Self::Long | Self::Double)
    }
}

impl fmt::Display for Primitive {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.keyword())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum InferredType {
    Any,
    Narrow,
    Wide,
    Reference,
    OneOf(Vec<Primitive>),
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ValueType {
    Primitive(Primitive),
    Object(String),
    Array(Box<ValueType>),
    Generic {
        base: String,
        params: Vec<ValueType>,
    },
    TypeVar {
        name: String,
        upper_bound: Option<Box<ValueType>>,
    },
    Wildcard {
        upper: Option<Box<ValueType>>,
        lower: Option<Box<ValueType>>,
    },
    Unresolved(InferredType),
}

impl ValueType {
    pub const INT: Self = Self::Primitive(Primitive::Int);
    pub const BOOL: Self = Self::Primitive(Primitive::Bool);
    pub const BYTE: Self = Self::Primitive(Primitive::Byte);
    pub const SHORT: Self = Self::Primitive(Primitive::Short);
    pub const CHAR: Self = Self::Primitive(Primitive::Char);
    pub const FLOAT: Self = Self::Primitive(Primitive::Float);
    pub const LONG: Self = Self::Primitive(Primitive::Long);
    pub const DOUBLE: Self = Self::Primitive(Primitive::Double);
    pub const VOID: Self = Self::Primitive(Primitive::Void);

    pub fn object(name: impl Into<String>) -> Self {
        Self::Object(name.into())
    }

    pub fn array(elem: ValueType) -> Self {
        Self::Array(Box::new(elem))
    }

    pub fn is_primitive(&self) -> bool {
        matches!(self, Self::Primitive(_))
    }

    pub fn is_object(&self) -> bool {
        matches!(self, Self::Object(_) | Self::Generic { .. })
    }

    pub fn is_array(&self) -> bool {
        matches!(self, Self::Array(_))
    }

    pub fn is_wide(&self) -> bool {
        matches!(self, Self::Primitive(Primitive::Long | Primitive::Double))
    }

    pub fn is_unresolved(&self) -> bool {
        matches!(self, Self::Unresolved(_))
    }

    pub fn reg_width(&self) -> u8 {
        if self.is_wide() { 2 } else { 1 }
    }
}

impl fmt::Display for ValueType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Primitive(p) => write!(f, "{p}"),
            Self::Object(name) => {
                let short = name.rsplit('.').next().unwrap_or(name);
                write!(f, "{short}")
            }
            Self::Array(elem) => write!(f, "{elem}[]"),
            Self::Generic { base, params } => {
                let short = base.rsplit('.').next().unwrap_or(base);
                write!(f, "{short}<")?;
                for (i, p) in params.iter().enumerate() {
                    if i > 0 {
                        write!(f, ", ")?;
                    }
                    write!(f, "{p}")?;
                }
                write!(f, ">")
            }
            Self::TypeVar { name, .. } => write!(f, "{name}"),
            Self::Wildcard { upper, lower } => {
                write!(f, "?")?;
                if let Some(u) = upper {
                    write!(f, " extends {u}")?;
                }
                if let Some(l) = lower {
                    write!(f, " super {l}")?;
                }
                Ok(())
            }
            Self::Unresolved(u) => write!(f, "?{u:?}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn primitive_display() {
        assert_eq!(ValueType::INT.to_string(), "int");
        assert_eq!(ValueType::VOID.to_string(), "void");
    }

    #[test]
    fn array_display() {
        let arr = ValueType::array(ValueType::INT);
        assert_eq!(arr.to_string(), "int[]");
    }

    #[test]
    fn object_display() {
        let s = ValueType::object("java.lang.String");
        assert_eq!(s.to_string(), "String");
    }

    #[test]
    fn generic_display() {
        let list_str = ValueType::Generic {
            base: "java.util.List".into(),
            params: vec![ValueType::object("java.lang.String")],
        };
        assert_eq!(list_str.to_string(), "List<String>");
    }

    #[test]
    fn wide_types() {
        assert!(ValueType::LONG.is_wide());
        assert!(ValueType::DOUBLE.is_wide());
        assert!(!ValueType::INT.is_wide());
    }
}
