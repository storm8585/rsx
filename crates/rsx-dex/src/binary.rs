use rsx_core::{Result, RsxError};

pub fn read_u16(data: &[u8], off: usize) -> Result<u16> {
    let bytes: [u8; 2] = data
        .get(off..off + 2)
        .and_then(|s| s.try_into().ok())
        .ok_or_else(|| RsxError::InvalidDex {
            reason: format!("truncated u16 at {off:#x}"),
        })?;
    Ok(u16::from_le_bytes(bytes))
}

pub fn read_u32(data: &[u8], off: usize) -> Result<u32> {
    let bytes: [u8; 4] = data
        .get(off..off + 4)
        .and_then(|s| s.try_into().ok())
        .ok_or_else(|| RsxError::InvalidDex {
            reason: format!("truncated u32 at {off:#x}"),
        })?;
    Ok(u32::from_le_bytes(bytes))
}

pub fn read_uleb128(data: &[u8], mut off: usize) -> Result<(u32, usize)> {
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

pub fn read_sleb128(data: &[u8], mut off: usize) -> Result<(i32, usize)> {
    let mut result = 0i32;
    let mut shift = 0u32;
    let mut byte;
    loop {
        byte = *data.get(off).ok_or_else(|| RsxError::InvalidDex {
            reason: format!("truncated sleb128 at {off:#x}"),
        })?;
        off += 1;
        result |= ((byte & 0x7f) as i32) << shift;
        shift += 7;
        if byte & 0x80 == 0 {
            break;
        }
        if shift >= 35 {
            return Err(RsxError::InvalidDex {
                reason: "invalid sleb128".into(),
            });
        }
    }
    if shift < 32 && (byte & 0x40) != 0 {
        result |= !0i32 << shift;
    }
    Ok((result, off))
}

pub fn decode_mutf8(bytes: &[u8], expected_utf16_len: usize) -> String {
    if bytes.is_ascii() {
        return std::str::from_utf8(bytes)
            .map(str::to_owned)
            .unwrap_or_default();
    }
    let mut utf16 = Vec::with_capacity(expected_utf16_len);
    let mut i = 0;
    while i < bytes.len() {
        let a = bytes[i];
        if a < 0x80 {
            utf16.push(a as u16);
            i += 1;
        } else if (a & 0xe0) == 0xc0 && i + 1 < bytes.len() {
            let b = bytes[i + 1];
            utf16.push((((a & 0x1f) as u16) << 6) | ((b & 0x3f) as u16));
            i += 2;
        } else if (a & 0xf0) == 0xe0 && i + 2 < bytes.len() {
            let b = bytes[i + 1];
            let c = bytes[i + 2];
            utf16.push(
                (((a & 0x0f) as u16) << 12) | (((b & 0x3f) as u16) << 6) | ((c & 0x3f) as u16),
            );
            i += 3;
        } else {
            utf16.push(0xfffd);
            i += 1;
        }
    }
    String::from_utf16_lossy(&utf16)
}
