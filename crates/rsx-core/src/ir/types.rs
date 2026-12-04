use serde::{Deserialize, Serialize};
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PrimitiveType {
    Boolean,
    Byte,
    Char,
    Short,
    Int,
    Float,
    Long,
    Double,
    Void,
}

impl PrimitiveType {
    pub fn descriptor(&self) -> &'static str {
        match self {
            Self::Boolean => "Z",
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

    pub fn java_name(&self) -> &'static str {
        match self {
            Self::Boolean => "boolean",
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

    pub fn is_wide(&self) -> bool {
        matches!(self, Self::Long | Self::Double)
    }
}

impl fmt::Display for PrimitiveType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.java_name())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum UnknownType {
    Any,
    Narrow,
    Wide,
    ObjectOrArray,
    OneOf(Vec<PrimitiveType>),
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ArgType {
    Primitive(PrimitiveType),
    Object(String),
    Array(Box<ArgType>),
    Generic {
        base: String,
        params: Vec<ArgType>,
    },
    TypeVariable {
        name: String,
        upper_bound: Option<Box<ArgType>>,
    },
    Wildcard {
        upper: Option<Box<ArgType>>,
        lower: Option<Box<ArgType>>,
    },
    Unknown(UnknownType),
}

impl ArgType {
    pub const INT: Self = Self::Primitive(PrimitiveType::Int);
    pub const BOOLEAN: Self = Self::Primitive(PrimitiveType::Boolean);
    pub const BYTE: Self = Self::Primitive(PrimitiveType::Byte);
    pub const SHORT: Self = Self::Primitive(PrimitiveType::Short);
    pub const CHAR: Self = Self::Primitive(PrimitiveType::Char);
    pub const FLOAT: Self = Self::Primitive(PrimitiveType::Float);
    pub const LONG: Self = Self::Primitive(PrimitiveType::Long);
    pub const DOUBLE: Self = Self::Primitive(PrimitiveType::Double);
    pub const VOID: Self = Self::Primitive(PrimitiveType::Void);

    pub fn object(name: impl Into<String>) -> Self {
        Self::Object(name.into())
    }

    pub fn array(elem: ArgType) -> Self {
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
        matches!(
            self,
            Self::Primitive(PrimitiveType::Long | PrimitiveType::Double)
        )
    }

    pub fn is_unknown(&self) -> bool {
        matches!(self, Self::Unknown(_))
    }

    pub fn register_size(&self) -> u8 {
        if self.is_wide() { 2 } else { 1 }
    }
}

impl fmt::Display for ArgType {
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
            Self::TypeVariable { name, .. } => write!(f, "{name}"),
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
            Self::Unknown(u) => write!(f, "?{u:?}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn primitive_display() {
        assert_eq!(ArgType::INT.to_string(), "int");
        assert_eq!(ArgType::VOID.to_string(), "void");
    }

    #[test]
    fn array_display() {
        let arr = ArgType::array(ArgType::INT);
        assert_eq!(arr.to_string(), "int[]");
    }

    #[test]
    fn object_display() {
        let s = ArgType::object("java.lang.String");
        assert_eq!(s.to_string(), "String");
    }

    #[test]
    fn generic_display() {
        let list_str = ArgType::Generic {
            base: "java.util.List".into(),
            params: vec![ArgType::object("java.lang.String")],
        };
        assert_eq!(list_str.to_string(), "List<String>");
    }

    #[test]
    fn wide_types() {
        assert!(ArgType::LONG.is_wide());
        assert!(ArgType::DOUBLE.is_wide());
        assert!(!ArgType::INT.is_wide());
    }
}
