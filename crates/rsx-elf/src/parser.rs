use crate::binary::read_cstr;
use crate::header::ElfHeader;
use crate::section::{read_sections, section_slice};
use crate::symbol::read_symbols;
use rsx_core::Result;
use rsx_core::ir::{NativeLib, NativeSection};

pub fn parse_elf(name: impl Into<String>, data: &[u8]) -> Result<NativeLib> {
    let hdr = ElfHeader::parse(data)?;
    let raw_sections = read_sections(data, &hdr)?;

    let shstrtab = section_slice(data, raw_sections.get(hdr.shstrndx));
    let sections = raw_sections
        .iter()
        .map(|s| NativeSection {
            name: read_cstr(shstrtab, s.name_idx as usize),
            address: s.addr,
            offset: s.offset,
            size: s.size,
        })
        .collect();

    let symbols = read_symbols(data, &raw_sections, hdr.is_64bit)?;

    Ok(NativeLib {
        name: name.into(),
        arch: hdr.arch,
        is_64bit: hdr.is_64bit,
        entry_point: hdr.entry_point,
        sections,
        symbols,
    })
}
