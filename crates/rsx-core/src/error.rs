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

    #[error(transparent)]
    Io(#[from] std::io::Error),
}
