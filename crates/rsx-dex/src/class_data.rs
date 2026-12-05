use crate::binary::read_uleb128;
use rsx_core::{Result, RsxError};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EncodedField {
    pub field_idx: u32,
    pub access_flags: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EncodedMethod {
    pub method_idx: u32,
    pub access_flags: u32,
    pub code_off: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ClassData {
    pub static_fields: Vec<EncodedField>,
    pub instance_fields: Vec<EncodedField>,
    pub direct_methods: Vec<EncodedMethod>,
    pub virtual_methods: Vec<EncodedMethod>,
}

impl ClassData {
    pub fn parse(data: &[u8], offset: u32) -> Result<Self> {
        if offset == 0 {
            return Ok(Self::default());
        }
        let mut cur = offset as usize;
        let (static_fields_size, next) = read_uleb128(data, cur)?;
        let (instance_fields_size, next) = read_uleb128(data, next)?;
        let (direct_methods_size, next) = read_uleb128(data, next)?;
        let (virtual_methods_size, next) = read_uleb128(data, next)?;
        cur = next;

        let static_fields = read_encoded_fields(data, &mut cur, static_fields_size as usize)?;
        let instance_fields = read_encoded_fields(data, &mut cur, instance_fields_size as usize)?;
        let direct_methods = read_encoded_methods(data, &mut cur, direct_methods_size as usize)?;
        let virtual_methods = read_encoded_methods(data, &mut cur, virtual_methods_size as usize)?;

        Ok(Self {
            static_fields,
            instance_fields,
            direct_methods,
            virtual_methods,
        })
    }
}

fn read_encoded_fields(data: &[u8], cur: &mut usize, count: usize) -> Result<Vec<EncodedField>> {
    let mut out = Vec::with_capacity(count);
    let mut idx = 0u32;
    for _ in 0..count {
        let (diff, next) = read_uleb128(data, *cur)?;
        let (flags, next) = read_uleb128(data, next)?;
        *cur = next;
        idx = idx.checked_add(diff).ok_or_else(|| RsxError::InvalidDex {
            reason: "field_idx overflow".into(),
        })?;
        out.push(EncodedField {
            field_idx: idx,
            access_flags: flags,
        });
    }
    Ok(out)
}

fn read_encoded_methods(data: &[u8], cur: &mut usize, count: usize) -> Result<Vec<EncodedMethod>> {
    let mut out = Vec::with_capacity(count);
    let mut idx = 0u32;
    for _ in 0..count {
        let (diff, next) = read_uleb128(data, *cur)?;
        let (flags, next) = read_uleb128(data, next)?;
        let (code_off, next) = read_uleb128(data, next)?;
        *cur = next;
        idx = idx.checked_add(diff).ok_or_else(|| RsxError::InvalidDex {
            reason: "method_idx overflow".into(),
        })?;
        out.push(EncodedMethod {
            method_idx: idx,
            access_flags: flags,
            code_off,
        });
    }
    Ok(out)
}
