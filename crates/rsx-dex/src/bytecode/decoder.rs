use crate::bytecode::code_item::CodeItem;
use crate::bytecode::format::{opcode_format, payload_len};
use crate::dex::DexFile;
use rsx_core::ir::{BinaryOp, CallKind, Cond, Instruction, Op, OpPayload, Operand, Reg, ValueType};
use rsx_core::{Result, RsxError};

pub fn decode_method_insns(
    dex: &DexFile<'_>,
    data: &[u8],
    code_off: u32,
) -> Result<Vec<Instruction>> {
    if code_off == 0 {
        return Ok(Vec::new());
    }
    let code = CodeItem::parse(data, code_off)?;
    decode_code_item_insns(dex, data, &code)
}

pub fn decode_code_item_insns(
    dex: &DexFile<'_>,
    data: &[u8],
    code: &CodeItem,
) -> Result<Vec<Instruction>> {
    let mut out = Vec::with_capacity(code.insns_units);
    let mut idx = 0usize;

    while idx < code.insns_units {
        let unit = code.unit(data, idx)?;
        if let Some(plen) = payload_len(code, data, idx, unit)? {
            idx += plen;
            continue;
        }

        let op = (unit & 0xff) as u8;
        let fmt = opcode_format(op);
        let len = fmt.unit_len();
        if idx + len > code.insns_units {
            break;
        }

        let insn = decode_one(dex, code, data, idx, unit, op)?;
        out.push(insn);
        idx += len;
    }

    Ok(out)
}

fn reg(index: u16, ty: ValueType) -> Reg {
    Reg {
        index,
        version: None,
        ty,
    }
}

fn nibble2(u: u16) -> u16 {
    (u >> 8) & 0x0f
}

fn nibble3(u: u16) -> u16 {
    (u >> 12) & 0x0f
}

fn byte1(u: u16) -> u16 {
    (u >> 8) & 0xff
}

fn signed_nibble3(u: u16) -> i64 {
    (u as i16 >> 12) as i64
}

fn signed_byte1(u: u16) -> i64 {
    ((u >> 8) as i8) as i64
}

fn read_u32_units(code: &CodeItem, data: &[u8], idx: usize) -> Result<u32> {
    let lo = code.unit(data, idx)? as u32;
    let hi = code.unit(data, idx + 1)? as u32;
    Ok((hi << 16) | lo)
}

fn read_u64_units(code: &CodeItem, data: &[u8], idx: usize) -> Result<u64> {
    let w0 = code.unit(data, idx)? as u64;
    let w1 = code.unit(data, idx + 1)? as u64;
    let w2 = code.unit(data, idx + 2)? as u64;
    let w3 = code.unit(data, idx + 3)? as u64;
    Ok(w0 | (w1 << 16) | (w2 << 32) | (w3 << 48))
}

fn branch_target(idx: usize, delta: i64, limit: usize) -> Result<u32> {
    let target = idx as i64 + delta;
    if target < 0 || target as usize >= limit {
        return Err(RsxError::InvalidDex {
            reason: format!("branch target {target} out of bounds (limit {limit}) at {idx:#x}"),
        });
    }
    Ok(target as u32)
}

fn decode_switch_payload(
    code: &CodeItem,
    data: &[u8],
    switch_idx: usize,
    table_off: usize,
) -> Result<(Vec<i32>, Vec<u32>)> {
    if table_off + 2 > code.insns_units {
        return Ok((Vec::new(), Vec::new()));
    }
    let ident = code.unit(data, table_off)?;
    let size = code.unit(data, table_off + 1)? as usize;

    match ident {
        0x0100 => {
            if table_off + 4 + size * 2 > code.insns_units {
                return Ok((Vec::new(), Vec::new()));
            }
            let first_key = read_u32_units(code, data, table_off + 2)? as i32;
            let mut keys = Vec::with_capacity(size);
            let mut targets = Vec::with_capacity(size);
            for i in 0..size {
                let delta = read_u32_units(code, data, table_off + 4 + i * 2)? as i32 as i64;
                if let Ok(t) = branch_target(switch_idx, delta, code.insns_units) {
                    keys.push(first_key.wrapping_add(i as i32));
                    targets.push(t);
                }
            }
            Ok((keys, targets))
        }
        0x0200 => {
            if table_off + 2 + size * 4 > code.insns_units {
                return Ok((Vec::new(), Vec::new()));
            }
            let mut keys = Vec::with_capacity(size);
            let mut targets = Vec::with_capacity(size);
            for i in 0..size {
                let key = read_u32_units(code, data, table_off + 2 + i * 2)? as i32;
                let delta =
                    read_u32_units(code, data, table_off + 2 + size * 2 + i * 2)? as i32 as i64;
                if let Ok(t) = branch_target(switch_idx, delta, code.insns_units) {
                    keys.push(key);
                    targets.push(t);
                }
            }
            Ok((keys, targets))
        }
        _ => Ok((Vec::new(), Vec::new())),
    }
}

fn decode_one(
    dex: &DexFile<'_>,
    code: &CodeItem,
    data: &[u8],
    idx: usize,
    unit: u16,
    op: u8,
) -> Result<Instruction> {
    let off = idx as u32;
    let mut insn = Instruction::new(Op::Nop, off);

    match op {
        0x00 => insn.op = Op::Nop,
        0x01 | 0x04 | 0x07 => {
            insn.op = Op::Copy;
            insn.dst = Some(reg(nibble2(unit), ValueType::VOID));
            insn.operands
                .push(Operand::Reg(reg(nibble3(unit), ValueType::VOID)));
        }
        0x02 | 0x05 | 0x08 => {
            insn.op = Op::Copy;
            insn.dst = Some(reg(byte1(unit), ValueType::VOID));
            insn.operands.push(Operand::Reg(reg(
                code.unit(data, idx + 1)?,
                ValueType::VOID,
            )));
        }
        0x03 | 0x06 | 0x09 => {
            insn.op = Op::Copy;
            insn.dst = Some(reg(code.unit(data, idx + 1)?, ValueType::VOID));
            insn.operands.push(Operand::Reg(reg(
                code.unit(data, idx + 2)?,
                ValueType::VOID,
            )));
        }
        0x0a..=0x0c => {
            insn.op = Op::CallResult;
            insn.dst = Some(reg(byte1(unit), ValueType::VOID));
        }
        0x0d => {
            insn.op = Op::CatchException;
            insn.dst = Some(reg(byte1(unit), ValueType::VOID));
        }
        0x0e => insn.op = Op::Return,
        0x0f..=0x11 => {
            insn.op = Op::Return;
            insn.operands
                .push(Operand::Reg(reg(byte1(unit), ValueType::VOID)));
        }
        0x12 => {
            insn.op = Op::Const;
            insn.dst = Some(reg(nibble2(unit), ValueType::INT));
            insn.operands.push(Operand::Int(signed_nibble3(unit)));
        }
        0x13 => {
            insn.op = Op::Const;
            insn.dst = Some(reg(byte1(unit), ValueType::INT));
            insn.operands
                .push(Operand::Int((code.unit(data, idx + 1)? as i16) as i64));
        }
        0x14 => {
            let val = read_u32_units(code, data, idx + 1)? as i32;
            insn.op = Op::Const;
            insn.dst = Some(reg(byte1(unit), ValueType::INT));
            insn.operands.push(Operand::Int(val as i64));
        }
        0x15 => {
            let val = ((code.unit(data, idx + 1)? as i16) as i32) << 16;
            insn.op = Op::Const;
            insn.dst = Some(reg(byte1(unit), ValueType::INT));
            insn.operands.push(Operand::Int(val as i64));
        }
        0x16 => {
            let val = (code.unit(data, idx + 1)? as i16) as i64;
            insn.op = Op::Const;
            insn.dst = Some(reg(byte1(unit), ValueType::LONG));
            insn.operands.push(Operand::Int(val));
        }
        0x17 => {
            let val = read_u32_units(code, data, idx + 1)? as i32 as i64;
            insn.op = Op::Const;
            insn.dst = Some(reg(byte1(unit), ValueType::LONG));
            insn.operands.push(Operand::Int(val));
        }
        0x18 => {
            let val = read_u64_units(code, data, idx + 1)? as i64;
            insn.op = Op::Const;
            insn.dst = Some(reg(byte1(unit), ValueType::LONG));
            insn.operands.push(Operand::Int(val));
        }
        0x19 => {
            let val = ((code.unit(data, idx + 1)? as i16) as i64) << 48;
            insn.op = Op::Const;
            insn.dst = Some(reg(byte1(unit), ValueType::LONG));
            insn.operands.push(Operand::Int(val));
        }
        0x1a => {
            let str_idx = code.unit(data, idx + 1)? as u32;
            let s = dex.get_string(str_idx)?;
            insn.op = Op::ConstStr;
            insn.dst = Some(reg(byte1(unit), ValueType::object("java.lang.String")));
            insn.operands.push(Operand::Str(s));
        }
        0x1b => {
            let str_idx = read_u32_units(code, data, idx + 1)?;
            let s = dex.get_string(str_idx)?;
            insn.op = Op::ConstStr;
            insn.dst = Some(reg(byte1(unit), ValueType::object("java.lang.String")));
            insn.operands.push(Operand::Str(s));
        }
        0x1c => {
            let type_idx = code.unit(data, idx + 1)? as u32;
            let ty = dex.get_value_type(type_idx)?;
            insn.op = Op::ConstClass;
            insn.dst = Some(reg(byte1(unit), ValueType::object("java.lang.Class")));
            insn.operands.push(Operand::Type(ty));
        }
        0x1d => {
            insn.op = Op::MonitorEnter;
            insn.operands
                .push(Operand::Reg(reg(byte1(unit), ValueType::VOID)));
        }
        0x1e => {
            insn.op = Op::MonitorExit;
            insn.operands
                .push(Operand::Reg(reg(byte1(unit), ValueType::VOID)));
        }
        0x1f => {
            let type_idx = code.unit(data, idx + 1)? as u32;
            let ty = dex.get_value_type(type_idx)?;
            let r = byte1(unit);
            insn.op = Op::CheckCast;
            insn.dst = Some(reg(r, ty.clone()));
            insn.operands.push(Operand::Reg(reg(r, ValueType::VOID)));
            insn.operands.push(Operand::Type(ty));
        }
        0x20 => {
            let type_idx = code.unit(data, idx + 1)? as u32;
            let ty = dex.get_value_type(type_idx)?;
            insn.op = Op::InstanceOf;
            insn.dst = Some(reg(nibble2(unit), ValueType::BOOL));
            insn.operands
                .push(Operand::Reg(reg(nibble3(unit), ValueType::VOID)));
            insn.operands.push(Operand::Type(ty));
        }
        0x21 => {
            insn.op = Op::ArrayLen;
            insn.dst = Some(reg(nibble2(unit), ValueType::INT));
            insn.operands
                .push(Operand::Reg(reg(nibble3(unit), ValueType::VOID)));
        }
        0x22 => {
            let type_idx = code.unit(data, idx + 1)? as u32;
            let ty = dex.get_value_type(type_idx)?;
            insn.op = Op::NewObject;
            insn.dst = Some(reg(byte1(unit), ty.clone()));
            insn.operands.push(Operand::Type(ty));
        }
        0x23 => {
            let type_idx = code.unit(data, idx + 1)? as u32;
            let ty = dex.get_value_type(type_idx)?;
            insn.op = Op::NewArray;
            insn.dst = Some(reg(nibble2(unit), ty.clone()));
            insn.operands
                .push(Operand::Reg(reg(nibble3(unit), ValueType::INT)));
            insn.operands.push(Operand::Type(ty));
        }
        0x24 => {
            let type_idx = code.unit(data, idx + 1)? as u32;
            let ty = dex.get_value_type(type_idx)?;
            let regs_word = code.unit(data, idx + 2)?;
            let count = ((unit >> 12) & 0x0f) as usize;
            let arg_regs = [
                regs_word & 0x0f,
                (regs_word >> 4) & 0x0f,
                (regs_word >> 8) & 0x0f,
                (regs_word >> 12) & 0x0f,
                (unit >> 8) & 0x0f,
            ];
            insn.op = Op::FilledArray;
            insn.operands.push(Operand::Type(ty));
            for &r in arg_regs.iter().take(count.min(5)) {
                insn.operands.push(Operand::Reg(reg(r, ValueType::VOID)));
            }
        }
        0x25 => {
            let type_idx = code.unit(data, idx + 1)? as u32;
            let ty = dex.get_value_type(type_idx)?;
            let start_reg = code.unit(data, idx + 2)?;
            let count = byte1(unit);
            insn.op = Op::FilledArray;
            insn.operands.push(Operand::Type(ty));
            for r in start_reg..start_reg.saturating_add(count) {
                insn.operands.push(Operand::Reg(reg(r, ValueType::VOID)));
            }
        }
        0x26 => {
            let delta = read_u32_units(code, data, idx + 1)? as i32 as i64;
            let table_off = branch_target(idx, delta, code.insns_units)? as usize;
            if table_off + 4 <= code.insns_units && code.unit(data, table_off)? == 0x0300 {
                let width = code.unit(data, table_off + 1)? as usize;
                let size = read_u32_units(code, data, table_off + 2)? as usize;
                let elem_ty = match width {
                    1 => ValueType::BYTE,
                    2 => ValueType::SHORT,
                    8 => ValueType::LONG,
                    _ => ValueType::INT,
                };
                let data_byte_off = code.insns_offset + (table_off + 4) * 2;
                let count = size.min(64);
                if width > 0 && data_byte_off + count * width <= data.len() {
                    insn.op = Op::FilledArray;
                    insn.dst = Some(reg(byte1(unit), ValueType::array(elem_ty.clone())));
                    insn.operands.push(Operand::Type(ValueType::array(elem_ty)));
                    for i in 0..count {
                        let off = data_byte_off + i * width;
                        let val: i64 = match width {
                            1 => data[off] as i8 as i64,
                            2 => i16::from_le_bytes([data[off], data[off + 1]]) as i64,
                            4 => i32::from_le_bytes([
                                data[off],
                                data[off + 1],
                                data[off + 2],
                                data[off + 3],
                            ]) as i64,
                            8 => i64::from_le_bytes([
                                data[off],
                                data[off + 1],
                                data[off + 2],
                                data[off + 3],
                                data[off + 4],
                                data[off + 5],
                                data[off + 6],
                                data[off + 7],
                            ]),
                            _ => 0,
                        };
                        insn.operands.push(Operand::Int(val));
                    }
                }
            }
        }
        0x27 => {
            insn.op = Op::Throw;
            insn.operands
                .push(Operand::Reg(reg(byte1(unit), ValueType::VOID)));
        }
        0x28 => {
            let target = branch_target(idx, signed_byte1(unit), code.insns_units)?;
            insn.op = Op::Jump;
            insn.operands.push(Operand::Int(target as i64));
        }
        0x29 => {
            let delta = code.unit(data, idx + 1)? as i16 as i64;
            let target = branch_target(idx, delta, code.insns_units)?;
            insn.op = Op::Jump;
            insn.operands.push(Operand::Int(target as i64));
        }
        0x2a => {
            let delta = read_u32_units(code, data, idx + 1)? as i32 as i64;
            let target = branch_target(idx, delta, code.insns_units)?;
            insn.op = Op::Jump;
            insn.operands.push(Operand::Int(target as i64));
        }
        0x2b | 0x2c => {
            let delta = read_u32_units(code, data, idx + 1)? as i32 as i64;
            let table_off = branch_target(idx, delta, code.insns_units)? as usize;
            let (keys, targets) = decode_switch_payload(code, data, idx, table_off)?;
            insn.op = Op::Switch;
            insn.operands
                .push(Operand::Reg(reg(byte1(unit), ValueType::INT)));
            insn.payload = OpPayload::Switch { keys, targets };
        }
        0x2d..=0x31 => {
            let u1 = code.unit(data, idx + 1)?;
            let (target, arg_ty) = match op {
                0x2d | 0x2e => (
                    "java.lang.Float.compare(float, float): int",
                    ValueType::FLOAT,
                ),
                0x2f | 0x30 => (
                    "java.lang.Double.compare(double, double): int",
                    ValueType::DOUBLE,
                ),
                _ => ("java.lang.Long.compare(long, long): int", ValueType::LONG),
            };
            insn.op = Op::Call;
            insn.dst = Some(reg(byte1(unit), ValueType::INT));
            insn.payload = OpPayload::Call {
                target: target.to_string(),
                kind: CallKind::Static,
                ret_type: ValueType::INT,
                param_types: vec![arg_ty.clone(), arg_ty.clone()],
            };
            insn.operands
                .push(Operand::Reg(reg(u1 & 0xff, arg_ty.clone())));
            insn.operands
                .push(Operand::Reg(reg((u1 >> 8) & 0xff, arg_ty)));
        }
        0x32..=0x37 => {
            let delta = code.unit(data, idx + 1)? as i16 as i64;
            let target = branch_target(idx, delta, code.insns_units)?;
            insn.op = Op::Branch;
            insn.payload = OpPayload::Cond(map_cond(op - 0x32));
            insn.operands
                .push(Operand::Reg(reg(nibble2(unit), ValueType::VOID)));
            insn.operands
                .push(Operand::Reg(reg(nibble3(unit), ValueType::VOID)));
            insn.operands.push(Operand::Int(target as i64));
        }
        0x38..=0x3d => {
            let delta = code.unit(data, idx + 1)? as i16 as i64;
            let target = branch_target(idx, delta, code.insns_units)?;
            insn.op = Op::Branch;
            insn.payload = OpPayload::Cond(map_cond(op - 0x38));
            insn.operands
                .push(Operand::Reg(reg(byte1(unit), ValueType::VOID)));
            insn.operands.push(Operand::Int(0));
            insn.operands.push(Operand::Int(target as i64));
        }
        0x44..=0x4a => {
            let u1 = code.unit(data, idx + 1)?;
            insn.op = Op::ArrayLoad;
            insn.dst = Some(reg(byte1(unit), ValueType::VOID));
            insn.operands
                .push(Operand::Reg(reg(u1 & 0xff, ValueType::VOID)));
            insn.operands
                .push(Operand::Reg(reg((u1 >> 8) & 0xff, ValueType::INT)));
        }
        0x4b..=0x51 => {
            let u1 = code.unit(data, idx + 1)?;
            insn.op = Op::ArrayStore;
            insn.operands
                .push(Operand::Reg(reg(u1 & 0xff, ValueType::VOID)));
            insn.operands
                .push(Operand::Reg(reg((u1 >> 8) & 0xff, ValueType::INT)));
            insn.operands
                .push(Operand::Reg(reg(byte1(unit), ValueType::VOID)));
        }
        0x52..=0x58 => {
            let field_idx = code.unit(data, idx + 1)? as u32;
            let f = dex.field(field_idx)?;
            let name = dex.get_string(f.name_idx)?;
            let ty = dex.get_value_type(f.type_idx as u32)?;
            insn.op = Op::FieldLoad;
            insn.dst = Some(reg(nibble2(unit), ty));
            insn.operands
                .push(Operand::Reg(reg(nibble3(unit), ValueType::VOID)));
            insn.payload = OpPayload::Field { target: name };
        }
        0x59..=0x5f => {
            let field_idx = code.unit(data, idx + 1)? as u32;
            let f = dex.field(field_idx)?;
            let name = dex.get_string(f.name_idx)?;
            insn.op = Op::FieldStore;
            insn.operands
                .push(Operand::Reg(reg(nibble2(unit), ValueType::VOID)));
            insn.operands
                .push(Operand::Reg(reg(nibble3(unit), ValueType::VOID)));
            insn.payload = OpPayload::Field { target: name };
        }
        0x60..=0x66 => {
            let field_idx = code.unit(data, idx + 1)? as u32;
            let f = dex.field(field_idx)?;
            let name = dex.get_string(f.name_idx)?;
            let ty = dex.get_value_type(f.type_idx as u32)?;
            insn.op = Op::StaticLoad;
            insn.dst = Some(reg(byte1(unit), ty));
            insn.payload = OpPayload::Field { target: name };
        }
        0x67..=0x6d => {
            let field_idx = code.unit(data, idx + 1)? as u32;
            let f = dex.field(field_idx)?;
            let name = dex.get_string(f.name_idx)?;
            insn.op = Op::StaticStore;
            insn.operands
                .push(Operand::Reg(reg(byte1(unit), ValueType::VOID)));
            insn.payload = OpPayload::Field { target: name };
        }
        0x6e..=0x72 => {
            let method_idx = code.unit(data, idx + 1)? as u32;
            let m = dex.method(method_idx)?;
            let proto = dex.proto(m.proto_idx as u32)?;
            let ret_type = dex.get_value_type(proto.return_type_idx)?;
            let param_indices = dex.type_list(proto.parameters_off)?;
            let sig = dex.method_signature(method_idx)?;
            let kind = map_call_kind(op - 0x6e);
            let regs_word = code.unit(data, idx + 2)?;
            let count = ((unit >> 12) & 0x0f) as usize;
            let arg_regs = [
                regs_word & 0x0f,
                (regs_word >> 4) & 0x0f,
                (regs_word >> 8) & 0x0f,
                (regs_word >> 12) & 0x0f,
                (unit >> 8) & 0x0f,
            ];
            let mut param_types = Vec::with_capacity(param_indices.len());
            for &ti in &param_indices {
                param_types.push(dex.get_value_type(ti as u32)?);
            }
            insn.op = Op::Call;
            insn.payload = OpPayload::Call {
                target: sig,
                kind,
                ret_type,
                param_types: param_types.clone(),
            };
            push_call_args(&mut insn, &arg_regs[..count.min(5)], kind, &param_types);
        }
        0x74..=0x78 => {
            let method_idx = code.unit(data, idx + 1)? as u32;
            let m = dex.method(method_idx)?;
            let proto = dex.proto(m.proto_idx as u32)?;
            let ret_type = dex.get_value_type(proto.return_type_idx)?;
            let param_indices = dex.type_list(proto.parameters_off)?;
            let sig = dex.method_signature(method_idx)?;
            let kind = map_call_kind(op - 0x74);
            let start_reg = code.unit(data, idx + 2)?;
            let count = byte1(unit);
            let mut param_types = Vec::with_capacity(param_indices.len());
            for &ti in &param_indices {
                param_types.push(dex.get_value_type(ti as u32)?);
            }
            insn.op = Op::Call;
            insn.payload = OpPayload::Call {
                target: sig,
                kind,
                ret_type,
                param_types: param_types.clone(),
            };
            let mut slot = 0usize;
            let total = count as usize;
            if kind != CallKind::Static && slot < total {
                insn.operands.push(Operand::Reg(reg(
                    start_reg.saturating_add(slot as u16),
                    ValueType::VOID,
                )));
                slot += 1;
            }
            for ty in param_types {
                if slot >= total {
                    break;
                }
                let width = if ty.is_wide() { 2 } else { 1 };
                insn.operands
                    .push(Operand::Reg(reg(start_reg.saturating_add(slot as u16), ty)));
                slot += width;
            }
        }
        0x7b..=0x8f => {
            let (ir_op, dst_ty) = match op {
                0x7b => (Op::Neg, ValueType::INT),
                0x7c => (Op::Not, ValueType::INT),
                0x7d => (Op::Neg, ValueType::LONG),
                0x7e => (Op::Not, ValueType::LONG),
                0x7f => (Op::Neg, ValueType::FLOAT),
                0x80 => (Op::Neg, ValueType::DOUBLE),
                0x81 | 0x88 => (Op::Cast, ValueType::LONG),
                0x82 | 0x85 | 0x8c => (Op::Cast, ValueType::FLOAT),
                0x83 | 0x86 | 0x89 => (Op::Cast, ValueType::DOUBLE),
                0x84 | 0x87 | 0x8a => (Op::Cast, ValueType::INT),
                0x8d => (Op::Cast, ValueType::BYTE),
                0x8e => (Op::Cast, ValueType::CHAR),
                0x8f => (Op::Cast, ValueType::SHORT),
                _ => (Op::Cast, ValueType::VOID),
            };
            insn.op = ir_op;
            insn.dst = Some(reg(nibble2(unit), dst_ty));
            insn.operands
                .push(Operand::Reg(reg(nibble3(unit), ValueType::VOID)));
        }
        0x90..=0xaf => {
            let u1 = code.unit(data, idx + 1)?;
            insn.op = Op::Binary;
            insn.dst = Some(reg(byte1(unit), ValueType::VOID));
            insn.operands
                .push(Operand::Reg(reg(u1 & 0xff, ValueType::VOID)));
            insn.operands
                .push(Operand::Reg(reg((u1 >> 8) & 0xff, ValueType::VOID)));
            if let Some(bin) = map_binary_3addr(op) {
                insn.payload = OpPayload::Binary(bin);
            }
        }
        0xb0..=0xcf => {
            let dst_reg = nibble2(unit);
            insn.op = Op::Binary;
            insn.dst = Some(reg(dst_reg, ValueType::VOID));
            insn.operands
                .push(Operand::Reg(reg(dst_reg, ValueType::VOID)));
            insn.operands
                .push(Operand::Reg(reg(nibble3(unit), ValueType::VOID)));
            if let Some(bin) = map_binary_2addr(op) {
                insn.payload = OpPayload::Binary(bin);
            }
        }
        0xd0..=0xd7 => {
            let lit = (code.unit(data, idx + 1)? as i16) as i64;
            insn.op = Op::Binary;
            insn.dst = Some(reg(nibble2(unit), ValueType::INT));
            insn.operands
                .push(Operand::Reg(reg(nibble3(unit), ValueType::INT)));
            insn.operands.push(Operand::Int(lit));
            if let Some(bin) = map_binary_idx(op - 0xd0) {
                insn.payload = OpPayload::Binary(bin);
            }
        }
        0xd8..=0xe2 => {
            let u1 = code.unit(data, idx + 1)?;
            let lit = ((u1 >> 8) as i8) as i64;
            insn.op = Op::Binary;
            insn.dst = Some(reg(byte1(unit), ValueType::INT));
            insn.operands
                .push(Operand::Reg(reg(u1 & 0xff, ValueType::INT)));
            insn.operands.push(Operand::Int(lit));
            if let Some(bin) = map_binary_idx(op - 0xd8) {
                insn.payload = OpPayload::Binary(bin);
            }
        }
        _ => {}
    }

    Ok(insn)
}

fn push_call_args(
    insn: &mut Instruction,
    arg_regs: &[u16],
    kind: CallKind,
    param_types: &[ValueType],
) {
    let mut slot = 0usize;
    if kind != CallKind::Static && slot < arg_regs.len() {
        insn.operands
            .push(Operand::Reg(reg(arg_regs[slot], ValueType::VOID)));
        slot += 1;
    }
    for ty in param_types {
        if slot >= arg_regs.len() {
            break;
        }
        let width = if ty.is_wide() { 2 } else { 1 };
        insn.operands
            .push(Operand::Reg(reg(arg_regs[slot], ty.clone())));
        slot += width;
    }
}

fn map_cond(idx: u8) -> Cond {
    match idx {
        0 => Cond::Eq,
        1 => Cond::Ne,
        2 => Cond::Lt,
        3 => Cond::Ge,
        4 => Cond::Gt,
        _ => Cond::Le,
    }
}

fn map_call_kind(idx: u8) -> CallKind {
    match idx {
        0 => CallKind::Virtual,
        1 => CallKind::Super,
        2 => CallKind::Direct,
        3 => CallKind::Static,
        _ => CallKind::Interface,
    }
}

fn map_binary_3addr(op: u8) -> Option<BinaryOp> {
    let idx = match op {
        0x90..=0x9a => op - 0x90,
        0x9b..=0xa5 => op - 0x9b,
        0xa6..=0xaa => op - 0xa6,
        _ => op - 0xab,
    };
    map_binary_idx(idx)
}

fn map_binary_2addr(op: u8) -> Option<BinaryOp> {
    let idx = match op {
        0xb0..=0xba => op - 0xb0,
        0xbb..=0xc5 => op - 0xbb,
        0xc6..=0xca => op - 0xc6,
        _ => op - 0xcb,
    };
    map_binary_idx(idx)
}

fn map_binary_idx(idx: u8) -> Option<BinaryOp> {
    match idx {
        0 => Some(BinaryOp::Add),
        1 => Some(BinaryOp::Sub),
        2 => Some(BinaryOp::Mul),
        3 => Some(BinaryOp::Div),
        4 => Some(BinaryOp::Rem),
        5 => Some(BinaryOp::And),
        6 => Some(BinaryOp::Or),
        7 => Some(BinaryOp::Xor),
        8 => Some(BinaryOp::Shl),
        9 => Some(BinaryOp::Shr),
        10 => Some(BinaryOp::UShr),
        _ => None,
    }
}
