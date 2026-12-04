use rsx_core::ir::{NativeArch, NativeLib, NativeSection, NativeSymbol};
use rsx_core::{Result, RsxError};

const ELF_MAGIC: [u8; 4] = [0x7f, b'E', b'L', b'F'];
const ELFCLASS32: u8 = 1;
const ELFCLASS64: u8 = 2;
const ELFDATA2LSB: u8 = 1;

const SHT_SYMTAB: u32 = 2;
const SHT_DYNSYM: u32 = 11;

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

    match data[4] {
        ELFCLASS64 => parse_elf64(name.into(), data),
        ELFCLASS32 => parse_elf32(name.into(), data),
        class => Err(RsxError::InvalidElf {
            reason: format!("unsupported ELF class: {class}"),
        }),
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

struct RawSection {
    name_idx: u32,
    sh_type: u32,
    addr: u64,
    offset: u64,
    size: u64,
    link: u32,
    entsize: u64,
}

fn parse_elf64(name: String, data: &[u8]) -> Result<NativeLib> {
    if data.len() < 64 {
        return Err(RsxError::InvalidElf {
            reason: "truncated ELF64 header".into(),
        });
    }

    let arch = map_machine(read_u16(data, 18)?);
    let entry_point = read_u64(data, 24)?;
    let shoff = read_u64(data, 40)? as usize;
    let shentsize = read_u16(data, 58)? as usize;
    let shnum = read_u16(data, 60)? as usize;
    let shstrndx = read_u16(data, 62)? as usize;

    let mut raw_sections = Vec::with_capacity(shnum);
    if shoff != 0 && shentsize >= 64 {
        for i in 0..shnum {
            let base = shoff + i * shentsize;
            if base + 64 > data.len() {
                break;
            }
            raw_sections.push(RawSection {
                name_idx: read_u32(data, base)?,
                sh_type: read_u32(data, base + 4)?,
                addr: read_u64(data, base + 16)?,
                offset: read_u64(data, base + 24)?,
                size: read_u64(data, base + 32)?,
                link: read_u32(data, base + 40)?,
                entsize: read_u64(data, base + 56)?,
            });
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

    let mut symbols = Vec::new();
    for sec in &raw_sections {
        if sec.sh_type != SHT_DYNSYM && sec.sh_type != SHT_SYMTAB {
            continue;
        }
        let entsize = if sec.entsize >= 24 {
            sec.entsize as usize
        } else {
            24
        };
        let sym_data = section_slice(data, Some(sec));
        let strtab = section_slice(data, raw_sections.get(sec.link as usize));
        let count = sym_data.len() / entsize;
        for i in 0..count {
            let off = i * entsize;
            let st_name = read_u32(sym_data, off)?;
            let st_info = sym_data[off + 4];
            let st_shndx = read_u16(sym_data, off + 6)?;
            let st_value = read_u64(sym_data, off + 8)?;
            let st_size = read_u64(sym_data, off + 16)?;
            let sym_name = read_cstr(strtab, st_name as usize);
            if sym_name.is_empty() {
                continue;
            }
            let bind = st_info >> 4;
            let sym_type = st_info & 0xf;
            symbols.push(NativeSymbol {
                name: sym_name,
                address: st_value,
                size: st_size,
                is_function: sym_type == STT_FUNC,
                is_exported: st_shndx != 0 && (bind == 1 || bind == 2),
            });
        }
    }

    Ok(NativeLib {
        name,
        arch,
        is_64bit: true,
        entry_point,
        sections,
        symbols,
    })
}

fn parse_elf32(name: String, data: &[u8]) -> Result<NativeLib> {
    if data.len() < 52 {
        return Err(RsxError::InvalidElf {
            reason: "truncated ELF32 header".into(),
        });
    }

    let arch = map_machine(read_u16(data, 18)?);
    let entry_point = read_u32(data, 24)? as u64;
    let shoff = read_u32(data, 32)? as usize;
    let shentsize = read_u16(data, 46)? as usize;
    let shnum = read_u16(data, 48)? as usize;
    let shstrndx = read_u16(data, 50)? as usize;

    let mut raw_sections = Vec::with_capacity(shnum);
    if shoff != 0 && shentsize >= 40 {
        for i in 0..shnum {
            let base = shoff + i * shentsize;
            if base + 40 > data.len() {
                break;
            }
            raw_sections.push(RawSection {
                name_idx: read_u32(data, base)?,
                sh_type: read_u32(data, base + 4)?,
                addr: read_u32(data, base + 12)? as u64,
                offset: read_u32(data, base + 16)? as u64,
                size: read_u32(data, base + 20)? as u64,
                link: read_u32(data, base + 24)?,
                entsize: read_u32(data, base + 36)? as u64,
            });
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

    let mut symbols = Vec::new();
    for sec in &raw_sections {
        if sec.sh_type != SHT_DYNSYM && sec.sh_type != SHT_SYMTAB {
            continue;
        }
        let entsize = if sec.entsize >= 16 {
            sec.entsize as usize
        } else {
            16
        };
        let sym_data = section_slice(data, Some(sec));
        let strtab = section_slice(data, raw_sections.get(sec.link as usize));
        let count = sym_data.len() / entsize;
        for i in 0..count {
            let off = i * entsize;
            let st_name = read_u32(sym_data, off)?;
            let st_value = read_u32(sym_data, off + 4)? as u64;
            let st_size = read_u32(sym_data, off + 8)? as u64;
            let st_info = sym_data[off + 12];
            let st_shndx = read_u16(sym_data, off + 14)?;
            let sym_name = read_cstr(strtab, st_name as usize);
            if sym_name.is_empty() {
                continue;
            }
            let bind = st_info >> 4;
            let sym_type = st_info & 0xf;
            symbols.push(NativeSymbol {
                name: sym_name,
                address: st_value,
                size: st_size,
                is_function: sym_type == STT_FUNC,
                is_exported: st_shndx != 0 && (bind == 1 || bind == 2),
            });
        }
    }

    Ok(NativeLib {
        name,
        arch,
        is_64bit: false,
        entry_point,
        sections,
        symbols,
    })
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
