use crate::binary::read_u32;
use rsx_core::{Result, RsxError};

const DEX_MAGIC_PREFIX: &[u8; 4] = b"dex\n";
const DEX_HEADER_SIZE: usize = 112;

#[derive(Debug, Clone)]
pub struct DexHeader {
    pub version: [u8; 3],
    pub checksum: u32,
    pub file_size: u32,
    pub header_size: u32,
    pub string_ids_size: u32,
    pub string_ids_off: u32,
    pub type_ids_size: u32,
    pub type_ids_off: u32,
    pub proto_ids_size: u32,
    pub proto_ids_off: u32,
    pub field_ids_size: u32,
    pub field_ids_off: u32,
    pub method_ids_size: u32,
    pub method_ids_off: u32,
    pub class_defs_size: u32,
    pub class_defs_off: u32,
}

impl DexHeader {
    pub fn parse(data: &[u8]) -> Result<Self> {
        if data.len() < DEX_HEADER_SIZE {
            return Err(RsxError::InvalidDex {
                reason: "file smaller than DEX header".into(),
            });
        }
        if &data[0..4] != DEX_MAGIC_PREFIX || data[7] != 0 {
            return Err(RsxError::InvalidDex {
                reason: "invalid DEX magic".into(),
            });
        }

        let file_size = read_u32(data, 32)?;
        if file_size as usize > data.len() {
            return Err(RsxError::InvalidDex {
                reason: format!(
                    "declared file_size {file_size} exceeds buffer {}",
                    data.len()
                ),
            });
        }

        let header_size = read_u32(data, 36)?;
        if (header_size as usize) < DEX_HEADER_SIZE {
            return Err(RsxError::InvalidDex {
                reason: format!("invalid header_size: {header_size}"),
            });
        }

        let endian_tag = read_u32(data, 40)?;
        if endian_tag != 0x1234_5678 {
            return Err(RsxError::InvalidDex {
                reason: format!("unsupported endian tag: {endian_tag:#x}"),
            });
        }

        let header = Self {
            version: [data[4], data[5], data[6]],
            checksum: read_u32(data, 8)?,
            file_size,
            header_size,
            string_ids_size: read_u32(data, 56)?,
            string_ids_off: read_u32(data, 60)?,
            type_ids_size: read_u32(data, 64)?,
            type_ids_off: read_u32(data, 68)?,
            proto_ids_size: read_u32(data, 72)?,
            proto_ids_off: read_u32(data, 76)?,
            field_ids_size: read_u32(data, 80)?,
            field_ids_off: read_u32(data, 84)?,
            method_ids_size: read_u32(data, 88)?,
            method_ids_off: read_u32(data, 92)?,
            class_defs_size: read_u32(data, 96)?,
            class_defs_off: read_u32(data, 100)?,
        };

        validate_table(
            data.len(),
            header.string_ids_off,
            header.string_ids_size,
            4,
            "string_ids",
        )?;
        validate_table(
            data.len(),
            header.type_ids_off,
            header.type_ids_size,
            4,
            "type_ids",
        )?;
        validate_table(
            data.len(),
            header.proto_ids_off,
            header.proto_ids_size,
            12,
            "proto_ids",
        )?;
        validate_table(
            data.len(),
            header.field_ids_off,
            header.field_ids_size,
            8,
            "field_ids",
        )?;
        validate_table(
            data.len(),
            header.method_ids_off,
            header.method_ids_size,
            8,
            "method_ids",
        )?;
        validate_table(
            data.len(),
            header.class_defs_off,
            header.class_defs_size,
            32,
            "class_defs",
        )?;

        Ok(header)
    }
}

fn validate_table(
    data_len: usize,
    offset: u32,
    count: u32,
    item_size: usize,
    name: &str,
) -> Result<()> {
    if count == 0 {
        return Ok(());
    }
    let end = (count as usize)
        .checked_mul(item_size)
        .and_then(|bytes| (offset as usize).checked_add(bytes))
        .ok_or_else(|| RsxError::InvalidDex {
            reason: format!("{name} table size overflow"),
        })?;
    if end > data_len {
        return Err(RsxError::InvalidDex {
            reason: format!("{name} table exceeds file bounds"),
        });
    }
    Ok(())
}
