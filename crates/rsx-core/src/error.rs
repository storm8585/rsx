use thiserror::Error;

pub type Result<T> = std::result::Result<T, RsxError>;

#[derive(Debug, Error)]
pub enum RsxError {
    #[error("{0}")]
    General(String),

    #[error("invalid dex: {reason}")]
    InvalidDex { reason: String },

    #[error("invalid elf: {reason}")]
    InvalidElf { reason: String },

    #[error("invalid class data at {offset:#x}: {reason}")]
    InvalidClassData { offset: u64, reason: String },

    #[error("unsupported opcode {opcode:#x} at {offset:#x}")]
    UnsupportedOpcode { opcode: u16, offset: u64 },

    #[error("decompile failed for {method}: {reason}")]
    DecompileFailed { method: String, reason: String },

    #[error("type inference failed: {0}")]
    TypeInferenceFailed(String),

    #[error("region analysis failed: {0}")]
    RegionAnalysisFailed(String),

    #[error("codegen failed: {0}")]
    CodegenFailed(String),

    #[error("pass '{pass_name}' failed on {target}: {reason}")]
    PassFailed {
        pass_name: String,
        target: String,
        reason: String,
    },

    #[error(transparent)]
    Io(#[from] std::io::Error),
}
