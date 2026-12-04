use rsx_core::ir::{NativeArch, NativeLib, NativeSection, NativeSymbol};
use rsx_core::{Result, RsxError};

const ELF_MAGIC: [u8; 4] = [0x7f, b'E', b'L', b'F'];
const ELFCLASS32: u8 = 1;
const ELFCLASS64: u8 = 2;
const ELFDATA2LSB: u8 = 1;

const SHT_SYMTAB: u32 = 2;
const SHT_DYNSYM: u32 = 11;
const SHN_LORESERVE: u16 = 0xff00;
const STT_FUNC: u8 = 2;

pub fn parse_elf(name: impl Into<String>, data: &[u8]) -> Result<NativeLib> {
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

    let min_sh = if is_64bit { 64 } else { 40 };
    let mut raw_sections = Vec::with_capacity(shnum);
    if shoff != 0 && shentsize >= min_sh {
        for i in 0..shnum {
            let base = shoff + i * shentsize;
            if base + min_sh > data.len() {
                break;
            }
            raw_sections.push(read_section(data, base, is_64bit)?);
        }
    }

    let shstrtab = section_slice(data, raw_sections.get(shstrndx));
    let sections = raw_sections
        .iter()
        .map(|s| NativeSection {
            name: read_cstr(shstrtab, s.name_idx as usize),
            address: s.addr,
            offset: s.offset,
            size: s.size,
        })
        .collect();

    let min_sym = if is_64bit { 24 } else { 16 };
    let mut symbols = Vec::new();
    for sec in &raw_sections {
        if sec.sh_type != SHT_DYNSYM && sec.sh_type != SHT_SYMTAB {
            continue;
        }
        let entsize = (sec.entsize as usize).max(min_sym);
        let sym_data = section_slice(data, Some(sec));
        let strtab = section_slice(data, raw_sections.get(sec.link as usize));
        let count = sym_data.len() / entsize;
        for i in 0..count {
            if let Some(sym) = read_symbol(sym_data, i * entsize, strtab, is_64bit)? {
                symbols.push(sym);
            }
        }
    }

    Ok(NativeLib {
        name: name.into(),
        arch,
        is_64bit,
        entry_point,
        sections,
        symbols,
    })
}

struct RawSection {
    name_idx: u32,
    sh_type: u32,
    addr: u64,
    offset: u64,
    size: u64,
    link: u32,
    entsize: u64,
}

fn read_section(data: &[u8], base: usize, is_64bit: bool) -> Result<RawSection> {
    if is_64bit {
        Ok(RawSection {
            name_idx: read_u32(data, base)?,
            sh_type: read_u32(data, base + 4)?,
            addr: read_u64(data, base + 16)?,
            offset: read_u64(data, base + 24)?,
            size: read_u64(data, base + 32)?,
            link: read_u32(data, base + 40)?,
            entsize: read_u64(data, base + 56)?,
        })
    } else {
        Ok(RawSection {
            name_idx: read_u32(data, base)?,
            sh_type: read_u32(data, base + 4)?,
            addr: read_u32(data, base + 12)? as u64,
            offset: read_u32(data, base + 16)? as u64,
            size: read_u32(data, base + 20)? as u64,
            link: read_u32(data, base + 24)?,
            entsize: read_u32(data, base + 36)? as u64,
        })
    }
}

fn read_symbol(
    sym_data: &[u8],
    off: usize,
    strtab: &[u8],
    is_64bit: bool,
) -> Result<Option<NativeSymbol>> {
    let (st_name, st_info, st_shndx, st_value, st_size) = if is_64bit {
        (
            read_u32(sym_data, off)?,
            sym_data[off + 4],
            read_u16(sym_data, off + 6)?,
            read_u64(sym_data, off + 8)?,
            read_u64(sym_data, off + 16)?,
        )
    } else {
        (
            read_u32(sym_data, off)?,
            sym_data[off + 12],
            read_u16(sym_data, off + 14)?,
            read_u32(sym_data, off + 4)? as u64,
            read_u32(sym_data, off + 8)? as u64,
        )
    };

    let name = read_cstr(strtab, st_name as usize);
    if name.is_empty() {
        return Ok(None);
    }

    let bind = st_info >> 4;
    let sym_type = st_info & 0xf;
    Ok(Some(NativeSymbol {
        name,
        address: st_value,
        size: st_size,
        is_function: sym_type == STT_FUNC,
        is_exported: st_shndx != 0 && st_shndx < SHN_LORESERVE && (bind == 1 || bind == 2),
    }))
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

fn read_u16(data: &[u8], off: usize) -> Result<u16> {
    let bytes: [u8; 2] = data
        .get(off..off + 2)
        .and_then(|s| s.try_into().ok())
        .ok_or_else(|| RsxError::InvalidElf {
            reason: format!("truncated u16 at {off:#x}"),
        })?;
    Ok(u16::from_le_bytes(bytes))
}

fn read_u32(data: &[u8], off: usize) -> Result<u32> {
    let bytes: [u8; 4] = data
        .get(off..off + 4)
        .and_then(|s| s.try_into().ok())
        .ok_or_else(|| RsxError::InvalidElf {
            reason: format!("truncated u32 at {off:#x}"),
        })?;
    Ok(u32::from_le_bytes(bytes))
}

fn read_u64(data: &[u8], off: usize) -> Result<u64> {
    let bytes: [u8; 8] = data
        .get(off..off + 8)
        .and_then(|s| s.try_into().ok())
        .ok_or_else(|| RsxError::InvalidElf {
            reason: format!("truncated u64 at {off:#x}"),
        })?;
    Ok(u64::from_le_bytes(bytes))
}

fn read_cstr(table: &[u8], idx: usize) -> String {
    let Some(slice) = table.get(idx..) else {
        return String::new();
    };
    let end = slice.iter().position(|&b| b == 0).unwrap_or(slice.len());
    String::from_utf8_lossy(&slice[..end]).into_owned()
}

fn section_slice<'a>(data: &'a [u8], sec: Option<&RawSection>) -> &'a [u8] {
    let Some(s) = sec else {
        return &[];
    };
    let start = s.offset as usize;
    let end = start.saturating_add(s.size as usize);
    data.get(start..end).unwrap_or(&[])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reject_non_elf() {
        let err = parse_elf("bad.so", b"not an elf").unwrap_err();
        assert!(matches!(err, RsxError::InvalidElf { .. }));
    }

    #[test]
    fn parse_minimal_elf64_arm64_with_jni() {
        let mut buf = vec![0u8; 64 + 64 * 3 + 24 * 2 + 32];
        buf[0..4].copy_from_slice(&ELF_MAGIC);
        buf[4] = ELFCLASS64;
        buf[5] = ELFDATA2LSB;
        buf[6] = 1;
        buf[16..18].copy_from_slice(&3u16.to_le_bytes());
        buf[18..20].copy_from_slice(&0xb7u16.to_le_bytes());
        buf[24..32].copy_from_slice(&0x1000u64.to_le_bytes());
        buf[40..48].copy_from_slice(&64u64.to_le_bytes());
        buf[58..60].copy_from_slice(&64u16.to_le_bytes());
        buf[60..62].copy_from_slice(&3u16.to_le_bytes());
        buf[62..64].copy_from_slice(&2u16.to_le_bytes());

        let strtab_off = 64 + 64 * 3 + 48;
        let sym_name = b"\0Java_com_example_Main_init\0";
        buf[strtab_off..strtab_off + sym_name.len()].copy_from_slice(sym_name);

        let sym_off = 64 + 64 * 3 + 24;
        buf[sym_off..sym_off + 4].copy_from_slice(&1u32.to_le_bytes());
        buf[sym_off + 4] = (1 << 4) | STT_FUNC;
        buf[sym_off + 6..sym_off + 8].copy_from_slice(&1u16.to_le_bytes());
        buf[sym_off + 8..sym_off + 16].copy_from_slice(&0x2000u64.to_le_bytes());
        buf[sym_off + 16..sym_off + 24].copy_from_slice(&0x40u64.to_le_bytes());

        let dynsym_sh = 64 + 64;
        buf[dynsym_sh + 4..dynsym_sh + 8].copy_from_slice(&SHT_DYNSYM.to_le_bytes());
        buf[dynsym_sh + 24..dynsym_sh + 32].copy_from_slice(&((64 + 64 * 3) as u64).to_le_bytes());
        buf[dynsym_sh + 32..dynsym_sh + 40].copy_from_slice(&48u64.to_le_bytes());
        buf[dynsym_sh + 40..dynsym_sh + 44].copy_from_slice(&2u32.to_le_bytes());
        buf[dynsym_sh + 56..dynsym_sh + 64].copy_from_slice(&24u64.to_le_bytes());

        let strtab_sh = 64 + 64 * 2;
        buf[strtab_sh + 4..strtab_sh + 8].copy_from_slice(&3u32.to_le_bytes());
        buf[strtab_sh + 24..strtab_sh + 32].copy_from_slice(&(strtab_off as u64).to_le_bytes());
        buf[strtab_sh + 32..strtab_sh + 40].copy_from_slice(&(sym_name.len() as u64).to_le_bytes());

        let lib = parse_elf("libnative.so", &buf).unwrap();
        assert_eq!(lib.arch, NativeArch::Arm64);
        assert!(lib.is_64bit);
        assert_eq!(lib.entry_point, 0x1000);
        let jni: Vec<_> = lib.jni_exports().collect();
        assert_eq!(jni.len(), 1);
        assert_eq!(jni[0].name, "Java_com_example_Main_init");
        assert!(jni[0].is_function);
    }
}
