use crate::binary::{read_u16, read_u32, read_u64};
use rsx_core::ir::NativeArch;
use rsx_core::{Result, RsxError};

const ELF_MAGIC: [u8; 4] = [0x7f, b'E', b'L', b'F'];
const ELFCLASS32: u8 = 1;
const ELFCLASS64: u8 = 2;
const ELFDATA2LSB: u8 = 1;

pub struct ElfHeader {
    pub is_64bit: bool,
    pub arch: NativeArch,
    pub entry_point: u64,
    pub shoff: usize,
    pub shentsize: usize,
    pub shnum: usize,
    pub shstrndx: usize,
}

impl ElfHeader {
    pub fn parse(data: &[u8]) -> Result<Self> {
        if data.len() < 16 || data[0..4] != ELF_MAGIC {
            return Err(RsxError::InvalidElf {
                reason: "missing ELF magic".into(),
            });
        }
        if data[5] != ELFDATA2LSB {
            return Err(RsxError::InvalidElf {
                reason: "only little-endian ELF is supported".into(),
            });
        }

        let is_64bit = match data[4] {
            ELFCLASS64 => true,
            ELFCLASS32 => false,
            class => {
                return Err(RsxError::InvalidElf {
                    reason: format!("unsupported ELF class: {class}"),
                });
            }
        };

        let min_header = if is_64bit { 64 } else { 52 };
        if data.len() < min_header {
            return Err(RsxError::InvalidElf {
                reason: "truncated ELF header".into(),
            });
        }

        let arch = map_machine(read_u16(data, 18)?);
        let (entry_point, shoff, shentsize, shnum, shstrndx) = if is_64bit {
            (
                read_u64(data, 24)?,
                read_u64(data, 40)? as usize,
                read_u16(data, 58)? as usize,
                read_u16(data, 60)? as usize,
                read_u16(data, 62)? as usize,
            )
        } else {
            (
                read_u32(data, 24)? as u64,
                read_u32(data, 32)? as usize,
                read_u16(data, 46)? as usize,
                read_u16(data, 48)? as usize,
                read_u16(data, 50)? as usize,
            )
        };

        Ok(Self {
            is_64bit,
            arch,
            entry_point,
            shoff,
            shentsize,
            shnum,
            shstrndx,
        })
    }
}

fn map_machine(machine: u16) -> NativeArch {
    match machine {
        0x03 => NativeArch::X86,
        0x28 => NativeArch::Arm,
        0x3e => NativeArch::X86_64,
        0xb7 => NativeArch::Arm64,
        0xf3 => NativeArch::RiscV64,
        other => NativeArch::Unknown(other),
    }
}
