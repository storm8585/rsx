use crate::binary::{read_cstr, read_u16, read_u32, read_u64};
use crate::section::{RawSection, SHT_DYNSYM, SHT_SYMTAB, section_slice};
use rsx_core::Result;
use rsx_core::ir::NativeSymbol;

const SHN_LORESERVE: u16 = 0xff00;
const STT_FUNC: u8 = 2;

pub fn read_symbols(
    data: &[u8],
    raw_sections: &[RawSection],
    is_64bit: bool,
) -> Result<Vec<NativeSymbol>> {
    let min_sym = if is_64bit { 24 } else { 16 };
    let mut symbols = Vec::new();
    for sec in raw_sections {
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
    Ok(symbols)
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
