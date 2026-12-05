use crate::binary::{read_u32, read_u64};
use crate::header::ElfHeader;
use rsx_core::Result;

pub const SHT_SYMTAB: u32 = 2;
pub const SHT_DYNSYM: u32 = 11;

pub struct RawSection {
    pub name_idx: u32,
    pub sh_type: u32,
    pub addr: u64,
    pub offset: u64,
    pub size: u64,
    pub link: u32,
    pub entsize: u64,
}

pub fn read_sections(data: &[u8], hdr: &ElfHeader) -> Result<Vec<RawSection>> {
    let min_sh = if hdr.is_64bit { 64 } else { 40 };
    let mut sections = Vec::with_capacity(hdr.shnum);
    if hdr.shoff == 0 || hdr.shentsize < min_sh {
        return Ok(sections);
    }
    for i in 0..hdr.shnum {
        let base = hdr.shoff + i * hdr.shentsize;
        if base + min_sh > data.len() {
            break;
        }
        sections.push(read_section(data, base, hdr.is_64bit)?);
    }
    Ok(sections)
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

pub fn section_slice<'a>(data: &'a [u8], sec: Option<&RawSection>) -> &'a [u8] {
    let Some(s) = sec else {
        return &[];
    };
    let start = s.offset as usize;
    let end = start.saturating_add(s.size as usize);
    data.get(start..end).unwrap_or(&[])
}
