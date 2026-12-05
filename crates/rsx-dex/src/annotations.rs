use crate::binary::{read_u32, read_uleb128};
use crate::descriptor::parse_descriptor;
use crate::dex::DexFile;
use rsx_core::ir::ValueType;
use std::collections::HashMap;

pub struct ClassSignatures {
    pub fields: HashMap<u32, String>,
    pub methods: HashMap<u32, String>,
}

pub fn read_class_signatures(
    dex: &DexFile<'_>,
    data: &[u8],
    annotations_off: u32,
) -> ClassSignatures {
    let mut out = ClassSignatures {
        fields: HashMap::new(),
        methods: HashMap::new(),
    };
    if annotations_off == 0 {
        return out;
    }
    let off = annotations_off as usize;
    let Ok(_class_ann_off) = read_u32(data, off) else {
        return out;
    };
    let Ok(fields_size) = read_u32(data, off + 4) else {
        return out;
    };
    let Ok(methods_size) = read_u32(data, off + 8) else {
        return out;
    };

    let mut cur = off + 16;
    for _ in 0..fields_size {
        let Ok(f_idx) = read_u32(data, cur) else {
            return out;
        };
        let Ok(ann_set_off) = read_u32(data, cur + 4) else {
            return out;
        };
        cur += 8;
        if let Some(sig) = find_signature_in_set(dex, data, ann_set_off) {
            out.fields.insert(f_idx, sig);
        }
    }
    for _ in 0..methods_size {
        let Ok(m_idx) = read_u32(data, cur) else {
            return out;
        };
        let Ok(ann_set_off) = read_u32(data, cur + 4) else {
            return out;
        };
        cur += 8;
        if let Some(sig) = find_signature_in_set(dex, data, ann_set_off) {
            out.methods.insert(m_idx, sig);
        }
    }
    out
}

fn find_signature_in_set(dex: &DexFile<'_>, data: &[u8], set_off: u32) -> Option<String> {
    if set_off == 0 {
        return None;
    }
    let off = set_off as usize;
    let count = read_u32(data, off).ok()? as usize;
    let mut cur = off + 4;
    for _ in 0..count {
        let item_off = read_u32(data, cur).ok()? as usize;
        cur += 4;
        if item_off >= data.len() {
            continue;
        }
        // skip visibility byte
        let (type_idx, p1) = read_uleb128(data, item_off + 1).ok()?;
        let (size, mut p) = read_uleb128(data, p1).ok()?;
        let is_sig = dex
            .get_type_name(type_idx)
            .is_ok_and(|d| d == "Ldalvik/annotation/Signature;");
        if !is_sig {
            continue;
        }
        for _ in 0..size {
            let (name_idx, next) = read_uleb128(data, p).ok()?;
            p = next;
            let is_value = dex.get_string(name_idx).is_ok_and(|n| n == "value");
            if is_value {
                return read_encoded_string_array(dex, data, p);
            }
        }
    }
    None
}

fn read_encoded_string_array(dex: &DexFile<'_>, data: &[u8], off: usize) -> Option<String> {
    let hdr = *data.get(off)?;
    if (hdr & 0x1f) != 0x1c {
        return None;
    }
    let (count, mut cur) = read_uleb128(data, off + 1).ok()?;
    let mut combined = String::new();
    for _ in 0..count {
        let elem_hdr = *data.get(cur)?;
        cur += 1;
        let val_type = elem_hdr & 0x1f;
        let val_arg = ((elem_hdr >> 5) & 0x07) as usize + 1;
        if val_type != 0x17 || val_arg > 4 || cur + val_arg > data.len() {
            return None;
        }
        let mut str_idx = 0u32;
        for b in 0..val_arg {
            str_idx |= (data[cur + b] as u32) << (b * 8);
        }
        cur += val_arg;
        combined.push_str(&dex.get_string(str_idx).ok()?);
    }
    Some(combined)
}

pub fn parse_field_signature(sig: &str) -> Option<ValueType> {
    let (ty, rest) = parse_sig_type(sig)?;
    if rest.is_empty() { Some(ty) } else { None }
}

pub fn parse_method_signature(sig: &str) -> Option<(Vec<ValueType>, ValueType)> {
    let mut s = sig;
    if s.starts_with('<') {
        let end = find_matching_angle(s)?;
        s = &s[end + 1..];
    }
    let after_paren = s.strip_prefix('(')?;
    let mut cur = after_paren;
    let mut params = Vec::new();
    while !cur.starts_with(')') {
        let (ty, rest) = parse_sig_type(cur)?;
        params.push(ty);
        cur = rest;
    }
    let ret_str = cur.strip_prefix(')')?;
    let (ret, _) = parse_sig_type(ret_str)?;
    Some((params, ret))
}

fn find_matching_angle(s: &str) -> Option<usize> {
    let mut depth = 0usize;
    for (i, b) in s.bytes().enumerate() {
        match b {
            b'<' => depth += 1,
            b'>' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
    }
    None
}

fn parse_sig_type(s: &str) -> Option<(ValueType, &str)> {
    if let Some(rest) = s.strip_prefix('[') {
        let (elem, rem) = parse_sig_type(rest)?;
        return Some((ValueType::array(elem), rem));
    }
    if let Some(rest) = s.strip_prefix('T') {
        let semi = rest.find(';')?;
        let name = &rest[..semi];
        return Some((
            ValueType::TypeVar {
                name: name.to_string(),
                upper_bound: None,
            },
            &rest[semi + 1..],
        ));
    }
    if let Some(rest) = s.strip_prefix('L') {
        let mut cur = rest;
        let mut base = String::new();
        let mut params = Vec::new();
        loop {
            let next_delim = cur.find(['<', ';', '.'])?;
            base.push_str(&cur[..next_delim].replace('/', "."));
            let delim = cur.as_bytes()[next_delim];
            cur = &cur[next_delim + 1..];
            match delim {
                b';' => {
                    let ty = if params.is_empty() {
                        ValueType::object(base)
                    } else {
                        ValueType::Generic { base, params }
                    };
                    return Some((ty, cur));
                }
                b'.' => {
                    base.push('.');
                    params.clear();
                }
                b'<' => {
                    params.clear();
                    while !cur.starts_with('>') {
                        if let Some(rem) = cur.strip_prefix('*') {
                            params.push(ValueType::Wildcard {
                                upper: None,
                                lower: None,
                            });
                            cur = rem;
                        } else if let Some(rem) = cur.strip_prefix('+') {
                            let (u, r) = parse_sig_type(rem)?;
                            params.push(ValueType::Wildcard {
                                upper: Some(Box::new(u)),
                                lower: None,
                            });
                            cur = r;
                        } else if let Some(rem) = cur.strip_prefix('-') {
                            let (l, r) = parse_sig_type(rem)?;
                            params.push(ValueType::Wildcard {
                                upper: None,
                                lower: Some(Box::new(l)),
                            });
                            cur = r;
                        } else {
                            let (p, r) = parse_sig_type(cur)?;
                            params.push(p);
                            cur = r;
                        }
                    }
                    cur = cur.strip_prefix('>')?;
                }
                _ => return None,
            }
        }
    }
    let first = s.get(..1)?;
    match first {
        "Z" | "B" | "C" | "S" | "I" | "J" | "F" | "D" | "V" => {
            Some((parse_descriptor(first), &s[1..]))
        }
        _ => None,
    }
}
