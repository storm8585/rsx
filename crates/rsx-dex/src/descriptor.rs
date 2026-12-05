use rsx_core::ir::{Primitive, ValueType};

pub fn parse_descriptor(desc: &str) -> ValueType {
    if let Some(rest) = desc.strip_prefix('[') {
        return ValueType::array(parse_descriptor(rest));
    }
    if let Some(inner) = desc.strip_prefix('L').and_then(|s| s.strip_suffix(';')) {
        return ValueType::object(inner.replace('/', "."));
    }
    match desc {
        "Z" => ValueType::Primitive(Primitive::Bool),
        "B" => ValueType::Primitive(Primitive::Byte),
        "C" => ValueType::Primitive(Primitive::Char),
        "S" => ValueType::Primitive(Primitive::Short),
        "I" => ValueType::Primitive(Primitive::Int),
        "J" => ValueType::Primitive(Primitive::Long),
        "F" => ValueType::Primitive(Primitive::Float),
        "D" => ValueType::Primitive(Primitive::Double),
        "V" => ValueType::Primitive(Primitive::Void),
        _ => ValueType::object(desc),
    }
}

pub fn descriptor_to_java(desc: &str) -> String {
    if let Some(rest) = desc.strip_prefix('[') {
        return format!("{}[]", descriptor_to_java(rest));
    }
    if let Some(inner) = desc.strip_prefix('L').and_then(|s| s.strip_suffix(';')) {
        return inner.replace('/', ".");
    }
    match desc {
        "V" => "void".into(),
        "Z" => "boolean".into(),
        "B" => "byte".into(),
        "S" => "short".into(),
        "C" => "char".into(),
        "I" => "int".into(),
        "J" => "long".into(),
        "F" => "float".into(),
        "D" => "double".into(),
        _ => desc.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn descriptor_conversion() {
        assert_eq!(descriptor_to_java("Ljava/lang/String;"), "java.lang.String");
        assert_eq!(descriptor_to_java("[I"), "int[]");
        assert_eq!(
            descriptor_to_java("[[Ljava/lang/Object;"),
            "java.lang.Object[][]"
        );
        assert_eq!(descriptor_to_java("V"), "void");
    }
}
