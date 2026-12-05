use std::collections::HashMap;

const RES_STRING_POOL_TYPE: u16 = 0x0001;
const RES_TABLE_TYPE: u16 = 0x0002;
const RES_XML_TYPE: u16 = 0x0003;
const RES_XML_START_ELEMENT_TYPE: u16 = 0x0102;
const RES_TABLE_PACKAGE_TYPE: u16 = 0x0200;
const RES_TABLE_TYPE_TYPE: u16 = 0x0201;

pub(crate) fn parse_axml_package_name(data: &[u8]) -> Option<String> {
    if data.len() < 8 || r_u16(data, 0) != Some(RES_XML_TYPE) {
        return None;
    }
    let header_size = r_u16(data, 2)? as usize;
    let mut pos = header_size.max(8);
    let mut strings: Vec<String> = Vec::new();

    while pos + 8 <= data.len() {
        let chunk_type = r_u16(data, pos)?;
        let chunk_size = r_u32(data, pos + 4)? as usize;
        if chunk_size < 8 || pos + chunk_size > data.len() {
            break;
        }
        let chunk = &data[pos..pos + chunk_size];
        if chunk_type == RES_STRING_POOL_TYPE {
            strings = parse_string_pool(chunk);
        } else if chunk_type == RES_XML_START_ELEMENT_TYPE {
            let hdr_size = r_u16(chunk, 2)? as usize;
            if hdr_size + 14 <= chunk.len() {
                let name_idx = r_u32(chunk, hdr_size + 4)? as usize;
                if strings.get(name_idx).map(String::as_str) == Some("manifest") {
                    let attr_start = r_u16(chunk, hdr_size + 8)? as usize;
                    let attr_size = r_u16(chunk, hdr_size + 10)? as usize;
                    let attr_count = r_u16(chunk, hdr_size + 12)? as usize;
                    if attr_size >= 12 {
                        for a in 0..attr_count {
                            let ap = hdr_size + attr_start + a * attr_size;
                            if ap + 12 > chunk.len() {
                                break;
                            }
                            let aname_idx = r_u32(chunk, ap + 4)? as usize;
                            let aval_idx = r_u32(chunk, ap + 8)? as usize;
                            if strings.get(aname_idx).map(String::as_str) == Some("package")
                                && let Some(pkg) = strings.get(aval_idx)
                                && !pkg.is_empty()
                            {
                                return Some(pkg.clone());
                            }
                        }
                    }
                }
            }
        }
        pos += chunk_size;
    }
    None
}

fn r_u16(data: &[u8], off: usize) -> Option<u16> {
    data.get(off..off + 2)
        .and_then(|s| s.try_into().ok())
        .map(u16::from_le_bytes)
}

fn r_u32(data: &[u8], off: usize) -> Option<u32> {
    data.get(off..off + 4)
        .and_then(|s| s.try_into().ok())
        .map(u32::from_le_bytes)
}

fn parse_string_pool(chunk: &[u8]) -> Vec<String> {
    if chunk.len() < 28 {
        return Vec::new();
    }
    let header_size = r_u16(chunk, 2).unwrap_or(0) as usize;
    let string_count = r_u32(chunk, 8).unwrap_or(0) as usize;
    let flags = r_u32(chunk, 16).unwrap_or(0);
    let strings_start = r_u32(chunk, 20).unwrap_or(0) as usize;
    let is_utf8 = (flags & (1 << 8)) != 0;

    if header_size + string_count * 4 > chunk.len() || strings_start > chunk.len() {
        return Vec::new();
    }

    let mut out = Vec::with_capacity(string_count);
    for i in 0..string_count {
        let off_rel = r_u32(chunk, header_size + i * 4).unwrap_or(0) as usize;
        let pos = strings_start.saturating_add(off_rel);
        if pos >= chunk.len() {
            out.push(String::new());
            continue;
        }
        if is_utf8 {
            let Some((_char_len, p1)) = read_len8(chunk, pos) else {
                out.push(String::new());
                continue;
            };
            let Some((byte_len, p2)) = read_len8(chunk, p1) else {
                out.push(String::new());
                continue;
            };
            let end = p2.saturating_add(byte_len).min(chunk.len());
            out.push(String::from_utf8_lossy(&chunk[p2..end]).into_owned());
        } else {
            let Some((char_len, p1)) = read_len16(chunk, pos) else {
                out.push(String::new());
                continue;
            };
            let byte_len = char_len.saturating_mul(2);
            let end = p1.saturating_add(byte_len).min(chunk.len());
            let mut units = Vec::with_capacity(char_len);
            let mut j = p1;
            while j + 1 < end {
                units.push(u16::from_le_bytes([chunk[j], chunk[j + 1]]));
                j += 2;
            }
            out.push(String::from_utf16_lossy(&units));
        }
    }
    out
}

fn read_len8(data: &[u8], off: usize) -> Option<(usize, usize)> {
    let b0 = *data.get(off)? as usize;
    if (b0 & 0x80) != 0 {
        let b1 = *data.get(off + 1)? as usize;
        Some((((b0 & 0x7f) << 8) | b1, off + 2))
    } else {
        Some((b0, off + 1))
    }
}

fn read_len16(data: &[u8], off: usize) -> Option<(usize, usize)> {
    let w0 = r_u16(data, off)? as usize;
    if (w0 & 0x8000) != 0 {
        let w1 = r_u16(data, off + 2)? as usize;
        Some((((w0 & 0x7fff) << 16) | w1, off + 4))
    } else {
        Some((w0, off + 2))
    }
}

pub fn parse_resources_arsc(data: &[u8]) -> HashMap<u32, String> {
    let mut map = HashMap::new();
    if data.len() < 12 || r_u16(data, 0) != Some(RES_TABLE_TYPE) {
        return map;
    }
    let header_size = r_u16(data, 2).unwrap_or(0) as usize;
    let total_size = (r_u32(data, 4).unwrap_or(0) as usize).min(data.len());
    let mut off = header_size;

    while off + 8 <= total_size {
        let chunk_type = r_u16(data, off).unwrap_or(0);
        let chunk_size = r_u32(data, off + 4).unwrap_or(0) as usize;
        if chunk_size < 8 || off + chunk_size > total_size {
            break;
        }
        let chunk = &data[off..off + chunk_size];
        if chunk_type == RES_TABLE_PACKAGE_TYPE {
            parse_package_chunk(chunk, &mut map);
        }
        off += chunk_size;
    }

    map
}

fn parse_package_chunk(pkg: &[u8], out: &mut HashMap<u32, String>) {
    if pkg.len() < 288 {
        return;
    }
    let pkg_hdr_size = r_u16(pkg, 2).unwrap_or(0) as usize;
    let pkg_id = r_u32(pkg, 8).unwrap_or(0x7f);
    let type_strings_off = r_u32(pkg, 268).unwrap_or(0) as usize;
    let key_strings_off = r_u32(pkg, 276).unwrap_or(0) as usize;

    let type_strings = if type_strings_off > 0 && type_strings_off + 8 <= pkg.len() {
        let sz = r_u32(pkg, type_strings_off + 4).unwrap_or(0) as usize;
        let end = type_strings_off.saturating_add(sz).min(pkg.len());
        if r_u16(pkg, type_strings_off) == Some(RES_STRING_POOL_TYPE) {
            parse_string_pool(&pkg[type_strings_off..end])
        } else {
            Vec::new()
        }
    } else {
        Vec::new()
    };

    let key_strings = if key_strings_off > 0 && key_strings_off + 8 <= pkg.len() {
        let sz = r_u32(pkg, key_strings_off + 4).unwrap_or(0) as usize;
        let end = key_strings_off.saturating_add(sz).min(pkg.len());
        if r_u16(pkg, key_strings_off) == Some(RES_STRING_POOL_TYPE) {
            parse_string_pool(&pkg[key_strings_off..end])
        } else {
            Vec::new()
        }
    } else {
        Vec::new()
    };

    if type_strings.is_empty() || key_strings.is_empty() {
        return;
    }

    let mut off = pkg_hdr_size;
    while off + 8 <= pkg.len() {
        let chunk_type = r_u16(pkg, off).unwrap_or(0);
        let chunk_size = r_u32(pkg, off + 4).unwrap_or(0) as usize;
        if chunk_size < 8 || off + chunk_size > pkg.len() {
            break;
        }
        if chunk_type == RES_TABLE_TYPE_TYPE {
            parse_type_chunk(
                &pkg[off..off + chunk_size],
                pkg_id,
                &type_strings,
                &key_strings,
                out,
            );
        }
        off += chunk_size;
    }
}

fn parse_type_chunk(
    chunk: &[u8],
    pkg_id: u32,
    type_strings: &[String],
    key_strings: &[String],
    out: &mut HashMap<u32, String>,
) {
    if chunk.len() < 20 {
        return;
    }
    let hdr_size = r_u16(chunk, 2).unwrap_or(0) as usize;
    let type_id = chunk[8] as u32;
    let entry_count = r_u32(chunk, 12).unwrap_or(0) as usize;
    let entries_start = r_u32(chunk, 16).unwrap_or(0) as usize;

    let Some(type_name) = type_id
        .checked_sub(1)
        .and_then(|idx| type_strings.get(idx as usize))
    else {
        return;
    };

    if hdr_size + entry_count * 4 > chunk.len() || entries_start > chunk.len() {
        return;
    }

    for entry_idx in 0..entry_count {
        let entry_off_rel = r_u32(chunk, hdr_size + entry_idx * 4).unwrap_or(u32::MAX);
        if entry_off_rel == u32::MAX {
            continue;
        }
        let pos = entries_start.saturating_add(entry_off_rel as usize);
        if pos + 8 > chunk.len() {
            continue;
        }
        let key_idx = r_u32(chunk, pos + 4).unwrap_or(u32::MAX) as usize;
        if let Some(key_name) = key_strings.get(key_idx)
            && !key_name.is_empty()
        {
            let res_id = (pkg_id << 24) | (type_id << 16) | (entry_idx as u32);
            out.entry(res_id)
                .or_insert_with(|| format!("R.{type_name}.{key_name}"));
        }
    }
}
