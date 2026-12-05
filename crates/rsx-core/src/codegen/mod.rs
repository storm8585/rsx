pub mod java;
pub mod kotlin;
pub mod save;
pub mod writer;

use crate::ir::ClassDef;
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OutputLang {
    #[default]
    Java,
    Kotlin,
    Auto,
}

impl OutputLang {
    pub fn is_kotlin_for(self, cls: &ClassDef) -> bool {
        match self {
            Self::Java => false,
            Self::Kotlin => true,
            Self::Auto => kotlin::is_kotlin_class(cls),
        }
    }
}

pub fn emit_class_with_lang(cls: &ClassDef, lang: OutputLang) -> String {
    static EMPTY: std::sync::LazyLock<HashMap<u32, String>> =
        std::sync::LazyLock::new(HashMap::new);
    emit_class_with_resources(cls, lang, &EMPTY)
}

pub fn emit_class_with_resources(
    cls: &ClassDef,
    lang: OutputLang,
    resources: &HashMap<u32, String>,
) -> String {
    if lang.is_kotlin_for(cls) {
        kotlin::emit_kotlin_class_with_resources(cls, resources)
    } else {
        java::emit_class_with_resources(cls, resources)
    }
}

pub use java::{emit_class, emit_method};
pub use kotlin::{emit_kotlin_class, is_composable_method, is_kotlin_class, recover_param_names};
pub use save::{
    save_classes_chunk, save_classes_chunk_with_lang, save_classes_chunk_with_resources,
    save_program,
};
pub use writer::SourceWriter;
