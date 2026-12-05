use rsx_core::{Result, RsxError};

pub fn read_u16(data: &[u8], off: usize) -> Result<u16> {
    let bytes: [u8; 2] = data
        .get(off..off + 2)
        .and_then(|s| s.try_into().ok())
        .ok_or_else(|| RsxError::InvalidElf {
            reason: format!("truncated u16 at {off:#x}"),
        })?;
    Ok(u16::from_le_bytes(bytes))
}

pub fn read_u32(data: &[u8], off: usize) -> Result<u32> {
    let bytes: [u8; 4] = data
        .get(off..off + 4)
        .and_then(|s| s.try_into().ok())
        .ok_or_else(|| RsxError::InvalidElf {
            reason: format!("truncated u32 at {off:#x}"),
        })?;
    Ok(u32::from_le_bytes(bytes))
}

pub fn read_u64(data: &[u8], off: usize) -> Result<u64> {
    let bytes: [u8; 8] = data
        .get(off..off + 8)
        .and_then(|s| s.try_into().ok())
        .ok_or_else(|| RsxError::InvalidElf {
            reason: format!("truncated u64 at {off:#x}"),
        })?;
    Ok(u64::from_le_bytes(bytes))
}

pub fn read_cstr(table: &[u8], idx: usize) -> String {
    let Some(slice) = table.get(idx..) else {
        return String::new();
    };
    let end = slice.iter().position(|&b| b == 0).unwrap_or(slice.len());
    String::from_utf8_lossy(&slice[..end]).into_owned()
}
