use bitflags::bitflags;
use std::fmt;

bitflags! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    pub struct Modifiers: u32 {
        const PUBLIC                = 0x0001;
        const PRIVATE               = 0x0002;
        const PROTECTED             = 0x0004;
        const STATIC                = 0x0008;
        const FINAL                 = 0x0010;
        const SYNCHRONIZED          = 0x0020;
        const VOLATILE              = 0x0040;
        const BRIDGE                = 0x0040;
        const TRANSIENT             = 0x0080;
        const VARARGS               = 0x0080;
        const NATIVE                = 0x0100;
        const INTERFACE             = 0x0200;
        const ABSTRACT              = 0x0400;
        const STRICT                = 0x0800;
        const SYNTHETIC             = 0x1000;
        const ANNOTATION            = 0x2000;
        const ENUM                  = 0x4000;
        const CONSTRUCTOR           = 0x1_0000;
        const DECLARED_SYNCHRONIZED = 0x2_0000;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemberScope {
    Class,
    Field,
    Method,
}

impl Modifiers {
    pub fn is_public(self) -> bool {
        self.contains(Self::PUBLIC)
    }
    pub fn is_private(self) -> bool {
        self.contains(Self::PRIVATE)
    }
    pub fn is_protected(self) -> bool {
        self.contains(Self::PROTECTED)
    }
    pub fn is_static(self) -> bool {
        self.contains(Self::STATIC)
    }
    pub fn is_final(self) -> bool {
        self.contains(Self::FINAL)
    }
    pub fn is_abstract(self) -> bool {
        self.contains(Self::ABSTRACT)
    }
    pub fn is_interface(self) -> bool {
        self.contains(Self::INTERFACE)
    }
    pub fn is_enum(self) -> bool {
        self.contains(Self::ENUM)
    }
    pub fn is_synthetic(self) -> bool {
        self.contains(Self::SYNTHETIC)
    }
    pub fn is_native(self) -> bool {
        self.contains(Self::NATIVE)
    }
    pub fn is_annotation(self) -> bool {
        self.contains(Self::ANNOTATION)
    }
    pub fn is_constructor(self) -> bool {
        self.contains(Self::CONSTRUCTOR)
    }

    pub fn is_package_private(self) -> bool {
        !self.is_public() && !self.is_private() && !self.is_protected()
    }

    pub fn format_java(self, scope: MemberScope) -> String {
        let mut parts = Vec::new();
        if self.is_public() {
            parts.push("public");
        }
        if self.is_private() {
            parts.push("private");
        }
        if self.is_protected() {
            parts.push("protected");
        }
        if self.is_static() {
            parts.push("static");
        }
        if self.is_final() {
            parts.push("final");
        }
        if self.is_abstract() && !self.is_interface() {
            parts.push("abstract");
        }
        if self.contains(Self::SYNCHRONIZED) && scope == MemberScope::Method {
            parts.push("synchronized");
        }
        if self.contains(Self::VOLATILE) && scope == MemberScope::Field {
            parts.push("volatile");
        }
        if self.contains(Self::TRANSIENT) && scope == MemberScope::Field {
            parts.push("transient");
        }
        if self.is_native() {
            parts.push("native");
        }
        if self.contains(Self::STRICT) {
            parts.push("strictfp");
        }
        parts.join(" ")
    }
}

impl fmt::Display for Modifiers {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.format_java(MemberScope::Class))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn abstract_class_keeps_abstract_keyword() {
        let m = Modifiers::PUBLIC | Modifiers::ABSTRACT;
        assert_eq!(m.format_java(MemberScope::Class), "public abstract");
    }

    #[test]
    fn interface_omits_abstract_keyword() {
        let m = Modifiers::PUBLIC | Modifiers::INTERFACE | Modifiers::ABSTRACT;
        assert_eq!(m.format_java(MemberScope::Class), "public");
    }
}
