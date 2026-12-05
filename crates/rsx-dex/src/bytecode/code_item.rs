use crate::binary::{read_u16, read_u32};
use rsx_core::{Result, RsxError};

#[derive(Debug, Clone, Copy)]
pub struct CodeItem {
    pub registers_size: u16,
    pub ins_size: u16,
    pub outs_size: u16,
    pub tries_size: u16,
    pub debug_info_off: u32,
    pub insns_offset: usize,
    pub insns_units: usize,
}

impl CodeItem {
    pub fn parse(data: &[u8], code_off: u32) -> Result<Self> {
        let off = code_off as usize;
        if off + 16 > data.len() {
            return Err(RsxError::InvalidDex {
                reason: format!("truncated code_item at {code_off:#x}"),
            });
        }
        let registers_size = read_u16(data, off)?;
        let ins_size = read_u16(data, off + 2)?;
        let outs_size = read_u16(data, off + 4)?;
        let tries_size = read_u16(data, off + 6)?;
        let debug_info_off = read_u32(data, off + 8)?;
        let insns_size = read_u32(data, off + 12)? as usize;
        let insns_offset = off + 16;
        let byte_len = insns_size
            .checked_mul(2)
            .ok_or_else(|| RsxError::InvalidDex {
                reason: "insns_size overflow".into(),
            })?;
        if insns_offset.saturating_add(byte_len) > data.len() {
            return Err(RsxError::InvalidDex {
                reason: format!("code_item insns exceed buffer at {code_off:#x}"),
            });
        }
        Ok(Self {
            registers_size,
            ins_size,
            outs_size,
            tries_size,
            debug_info_off,
            insns_offset,
            insns_units: insns_size,
        })
    }

    pub fn unit(&self, data: &[u8], idx: usize) -> Result<u16> {
        read_u16(data, self.insns_offset + idx * 2)
    }
}
