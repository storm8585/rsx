use crate::bytecode::code_item::CodeItem;
use rsx_core::Result;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InsnFormat {
    F10x,
    F12x,
    F11n,
    F11x,
    F10t,
    F20t,
    F20bc,
    F22x,
    F21t,
    F21s,
    F21h,
    F21c,
    F23x,
    F22b,
    F22t,
    F22s,
    F22c,
    F30t,
    F32x,
    F31i,
    F31t,
    F31c,
    F35c,
    F3rc,
    F45cc,
    F4rcc,
    F51l,
}

impl InsnFormat {
    pub fn unit_len(self) -> usize {
        match self {
            Self::F10x | Self::F12x | Self::F11n | Self::F11x | Self::F10t => 1,
            Self::F20t
            | Self::F20bc
            | Self::F22x
            | Self::F21t
            | Self::F21s
            | Self::F21h
            | Self::F21c
            | Self::F23x
            | Self::F22b
            | Self::F22t
            | Self::F22s
            | Self::F22c => 2,
            Self::F30t
            | Self::F32x
            | Self::F31i
            | Self::F31t
            | Self::F31c
            | Self::F35c
            | Self::F3rc => 3,
            Self::F45cc | Self::F4rcc => 4,
            Self::F51l => 5,
        }
    }
}

pub fn opcode_format(op: u8) -> InsnFormat {
    match op {
        0x00 | 0x0e | 0x73 | 0x79 | 0x7a | 0xe3..=0xf9 => InsnFormat::F10x,
        0x01 | 0x04 | 0x07 | 0x21 | 0x7b..=0x8f | 0xb0..=0xcf => InsnFormat::F12x,
        0x12 => InsnFormat::F11n,
        0x0a..=0x0d | 0x0f..=0x11 | 0x1d | 0x1e | 0x27 => InsnFormat::F11x,
        0x28 => InsnFormat::F10t,
        0x29 => InsnFormat::F20t,
        0x02 | 0x05 | 0x08 => InsnFormat::F22x,
        0x38..=0x3d => InsnFormat::F21t,
        0x13 | 0x16 => InsnFormat::F21s,
        0x15 | 0x19 => InsnFormat::F21h,
        0x1a | 0x1c | 0x1f | 0x22 | 0x60..=0x6d | 0xfe..=0xff => InsnFormat::F21c,
        0x2d..=0x31 | 0x44..=0x51 | 0x90..=0xaf => InsnFormat::F23x,
        0xd8..=0xe2 => InsnFormat::F22b,
        0x32..=0x37 => InsnFormat::F22t,
        0xd0..=0xd7 => InsnFormat::F22s,
        0x20 | 0x23 | 0x52..=0x5f => InsnFormat::F22c,
        0x2a => InsnFormat::F30t,
        0x03 | 0x06 | 0x09 => InsnFormat::F32x,
        0x14 | 0x17 => InsnFormat::F31i,
        0x26 | 0x2b | 0x2c => InsnFormat::F31t,
        0x1b => InsnFormat::F31c,
        0x24 | 0x6e..=0x72 | 0xfc => InsnFormat::F35c,
        0x25 | 0x74..=0x78 | 0xfd => InsnFormat::F3rc,
        0xfa => InsnFormat::F45cc,
        0xfb => InsnFormat::F4rcc,
        0x18 => InsnFormat::F51l,
        0x3e..=0x43 => InsnFormat::F10x,
    }
}

pub fn payload_len(code: &CodeItem, data: &[u8], idx: usize, unit: u16) -> Result<Option<usize>> {
    match unit {
        0x0100 => {
            if idx + 2 > code.insns_units {
                return Ok(Some(code.insns_units - idx));
            }
            let size = code.unit(data, idx + 1)? as usize;
            Ok(Some(size * 2 + 4))
        }
        0x0200 => {
            if idx + 2 > code.insns_units {
                return Ok(Some(code.insns_units - idx));
            }
            let size = code.unit(data, idx + 1)? as usize;
            Ok(Some(size * 4 + 2))
        }
        0x0300 => {
            if idx + 4 > code.insns_units {
                return Ok(Some(code.insns_units - idx));
            }
            let width = code.unit(data, idx + 1)? as usize;
            let lo = code.unit(data, idx + 2)? as u32;
            let hi = code.unit(data, idx + 3)? as u32;
            let size = ((hi << 16) | lo) as usize;
            Ok(Some((size * width).div_ceil(2) + 4))
        }
        _ => Ok(None),
    }
}
