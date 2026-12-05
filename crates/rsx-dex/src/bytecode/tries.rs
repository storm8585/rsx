use crate::binary::{read_sleb128, read_u16, read_u32, read_uleb128};
use crate::bytecode::code_item::CodeItem;
use crate::descriptor::descriptor_to_java;
use crate::dex::DexFile;
use rsx_core::Result;
use rsx_core::ir::{CatchHandler, TryRange};

pub fn decode_tries(dex: &DexFile<'_>, data: &[u8], code: &CodeItem) -> Result<Vec<TryRange>> {
    if code.tries_size == 0 {
        return Ok(Vec::new());
    }

    let mut tries_off = code.insns_offset + code.insns_units * 2;
    if !code.insns_units.is_multiple_of(2) {
        tries_off += 2;
    }

    let tries_count = code.tries_size as usize;
    let handlers_base = tries_off + tries_count * 8;
    if handlers_base > data.len() {
        return Ok(Vec::new());
    }

    let mut out = Vec::with_capacity(tries_count);
    for i in 0..tries_count {
        let item_off = tries_off + i * 8;
        let start_addr = read_u32(data, item_off)?;
        let insn_count = read_u16(data, item_off + 4)? as u32;
        let handler_off = read_u16(data, item_off + 6)? as usize;

        let mut cur = handlers_base + handler_off;
        if cur >= data.len() {
            continue;
        }
        let (size, next) = read_sleb128(data, cur)?;
        cur = next;

        let typed_count = size.unsigned_abs() as usize;
        let mut handlers = Vec::with_capacity(typed_count + 1);
        for _ in 0..typed_count {
            let (type_idx, next) = read_uleb128(data, cur)?;
            let (addr, next) = read_uleb128(data, next)?;
            cur = next;
            let ty = descriptor_to_java(&dex.get_type_name(type_idx)?);
            handlers.push(CatchHandler {
                catch_type: Some(ty),
                handler_offset: addr,
            });
        }

        if size <= 0 {
            let (catch_all_addr, _) = read_uleb128(data, cur)?;
            handlers.push(CatchHandler {
                catch_type: None,
                handler_offset: catch_all_addr,
            });
        }

        out.push(TryRange {
            start_offset: start_addr,
            end_offset: start_addr.saturating_add(insn_count),
            handlers,
        });
    }

    Ok(out)
}
