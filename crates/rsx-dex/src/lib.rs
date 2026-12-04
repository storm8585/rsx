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

#[derive(Debug)]
pub struct DexFile<'a> {
    data: &'a [u8],
    pub header: DexHeader,
}

impl<'a> DexFile<'a> {
    pub fn parse(data: &'a [u8]) -> Result<Self> {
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

        let header = DexHeader {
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

        Ok(Self { data, header })
    }

    pub fn get_string(&self, idx: u32) -> Result<String> {
        if idx >= self.header.string_ids_size {
            return Err(RsxError::InvalidDex {
                reason: format!("string index {idx} out of bounds"),
            });
        }
        let id_off = self.header.string_ids_off as usize + (idx as usize) * 4;
        let data_off = read_u32(self.data, id_off)? as usize;
        let (utf16_len, str_start) = read_uleb128(self.data, data_off)?;
        let slice = self
            .data
            .get(str_start..)
            .ok_or_else(|| RsxError::InvalidDex {
                reason: format!("string data out of bounds at {str_start:#x}"),
            })?;
        let end = slice.iter().position(|&b| b == 0).unwrap_or(slice.len());
        Ok(decode_mutf8(&slice[..end], utf16_len as usize))
    }

    pub fn get_type_name(&self, idx: u32) -> Result<String> {
        if idx >= self.header.type_ids_size {
            return Err(RsxError::InvalidDex {
                reason: format!("type index {idx} out of bounds"),
            });
        }
        let off = self.header.type_ids_off as usize + (idx as usize) * 4;
        let descriptor_idx = read_u32(self.data, off)?;
        self.get_string(descriptor_idx)
    }

    pub fn version_str(&self) -> String {
        String::from_utf8_lossy(&self.header.version).into_owned()
    }
}

fn decode_mutf8(bytes: &[u8], expected_utf16_len: usize) -> String {
    let mut utf16 = Vec::with_capacity(expected_utf16_len);
    let mut i = 0;
    while i < bytes.len() {
        let a = bytes[i];
        if a < 0x80 {
            utf16.push(a as u16);
            i += 1;
        } else if (a & 0xe0) == 0xc0 && i + 1 < bytes.len() {
            let b = bytes[i + 1];
            let unit = (((a & 0x1f) as u16) << 6) | ((b & 0x3f) as u16);
            utf16.push(unit);
            i += 2;
        } else if (a & 0xf0) == 0xe0 && i + 2 < bytes.len() {
            let b = bytes[i + 1];
            let c = bytes[i + 2];
            let unit =
                (((a & 0x0f) as u16) << 12) | (((b & 0x3f) as u16) << 6) | ((c & 0x3f) as u16);
            utf16.push(unit);
            i += 3;
        } else {
            utf16.push(0xfffd);
            i += 1;
        }
    }
    String::from_utf16_lossy(&utf16)
}

fn read_u32(data: &[u8], off: usize) -> Result<u32> {
    let bytes: [u8; 4] = data
        .get(off..off + 4)
        .and_then(|s| s.try_into().ok())
        .ok_or_else(|| RsxError::InvalidDex {
            reason: format!("truncated u32 at {off:#x}"),
        })?;
    Ok(u32::from_le_bytes(bytes))
}

fn read_uleb128(data: &[u8], mut off: usize) -> Result<(u32, usize)> {
    let mut result = 0u32;
    let mut shift = 0u32;
    loop {
        let byte = *data.get(off).ok_or_else(|| RsxError::InvalidDex {
            reason: format!("truncated uleb128 at {off:#x}"),
        })?;
        off += 1;
        result |= ((byte & 0x7f) as u32) << shift;
        if byte & 0x80 == 0 {
            return Ok((result, off));
        }
        shift += 7;
        if shift >= 35 {
            return Err(RsxError::InvalidDex {
                reason: "invalid uleb128".into(),
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reject_invalid_magic() {
        let buf = vec![0u8; 112];
        let err = DexFile::parse(&buf).unwrap_err();
        assert!(matches!(err, RsxError::InvalidDex { .. }));
    }

    #[test]
    fn reject_truncated_file_size() {
        let mut buf = vec![0u8; 112];
        buf[0..8].copy_from_slice(b"dex\n035\0");
        buf[32..36].copy_from_slice(&512u32.to_le_bytes());
        buf[36..40].copy_from_slice(&112u32.to_le_bytes());
        buf[40..44].copy_from_slice(&0x1234_5678u32.to_le_bytes());
        let err = DexFile::parse(&buf).unwrap_err();
        assert!(matches!(err, RsxError::InvalidDex { .. }));
    }

    #[test]
    fn parse_minimal_dex_header_and_mutf8_string() {
        let mut buf = vec![0u8; 128];
        buf[0..8].copy_from_slice(b"dex\n035\0");
        buf[32..36].copy_from_slice(&128u32.to_le_bytes());
        buf[36..40].copy_from_slice(&112u32.to_le_bytes());
        buf[40..44].copy_from_slice(&0x1234_5678u32.to_le_bytes());
        buf[56..60].copy_from_slice(&1u32.to_le_bytes());
        buf[60..64].copy_from_slice(&112u32.to_le_bytes());
        buf[112..116].copy_from_slice(&116u32.to_le_bytes());
        buf[116] = 3;
        buf[117..122].copy_from_slice(&[b'a', 0xc0, 0x80, b'b', 0]);

        let dex = DexFile::parse(&buf).unwrap();
        assert_eq!(dex.version_str(), "035");
        assert_eq!(dex.get_string(0).unwrap(), "a\0b");
    }
}
