use crate::error::Result;
use crate::ir::{ClassDef, ConstValue, Instruction, MethodDef, Op, OpPayload, Operand, ValueType};
use crate::pass::{Pass, PassScope};
use std::collections::HashMap;

pub struct ExtractFieldInitPass;

impl Pass for ExtractFieldInitPass {
    fn name(&self) -> &str {
        "extract-field-init"
    }

    fn scope(&self) -> PassScope {
        PassScope::Class
    }

    fn run_class(&self, class: &mut ClassDef) -> Result<bool> {
        resolve_synthetic_accessors(class);
        if class.fields.is_empty() {
            return Ok(true);
        }

        let mut field_idx_by_name: HashMap<String, usize> = HashMap::new();
        for (idx, f) in class.fields.iter().enumerate() {
            if f.modifiers.is_static() && f.init.is_none() {
                field_idx_by_name.insert(f.name.clone(), idx);
            }
        }
        if field_idx_by_name.is_empty() {
            return Ok(true);
        }

        let Some(clinit) = class.methods.iter_mut().find(|m| m.is_static_init()) else {
            return extract_instance_field_inits(class);
        };

        for blk in &mut clinit.blocks {
            let mut changed = false;
            for insn in &mut blk.insns {
                if insn.op != Op::StaticStore {
                    continue;
                }
                let OpPayload::Field { target } = &insn.payload else {
                    continue;
                };
                let Some(&f_idx) = field_idx_by_name.get(target) else {
                    continue;
                };
                let Some(arg) = insn.operands.first() else {
                    continue;
                };
                let f_ty = &class.fields[f_idx].ty;
                if let Some(cv) = extract_const_value(arg, f_ty) {
                    class.fields[f_idx].init = Some(cv);
                    insn.op = Op::Nop;
                    changed = true;
                }
            }
            if changed {
                blk.insns.retain(|i| i.op != Op::Nop);
            }
        }

        extract_instance_field_inits(class)
    }
}

fn extract_instance_field_inits(class: &mut ClassDef) -> Result<bool> {
    let ctors_count = class.methods.iter().filter(|m| m.is_constructor()).count();
    if ctors_count != 1 {
        return Ok(true);
    }

    let mut inst_fields: HashMap<String, usize> = HashMap::new();
    for (idx, f) in class.fields.iter().enumerate() {
        if !f.modifiers.is_static() && f.init.is_none() {
            inst_fields.insert(f.name.clone(), idx);
        }
    }
    if inst_fields.is_empty() {
        return Ok(true);
    }

    let Some(ctor) = class.methods.iter_mut().find(|m| m.is_constructor()) else {
        return Ok(true);
    };
    let this_reg = ctor
        .param_reg_map()
        .into_iter()
        .find_map(|(r, p)| p.is_none().then_some(r));
    let Some(this_reg) = this_reg else {
        return Ok(true);
    };

    for blk in &mut ctor.blocks {
        let mut changed = false;
        for insn in &mut blk.insns {
            if insn.op != Op::FieldStore {
                continue;
            }
            let OpPayload::Field { target } = &insn.payload else {
                continue;
            };
            let Some(&f_idx) = inst_fields.get(target) else {
                continue;
            };
            let Some(Operand::Reg(recv)) = insn.operands.get(1) else {
                continue;
            };
            if recv.index != this_reg || recv.version != Some(0) {
                continue;
            }
            let Some(arg) = insn.operands.first() else {
                continue;
            };
            let f_ty = &class.fields[f_idx].ty;
            if let Some(cv) = extract_const_value(arg, f_ty) {
                class.fields[f_idx].init = Some(cv);
                insn.op = Op::Nop;
                changed = true;
            }
        }
        if changed {
            blk.insns.retain(|i| i.op != Op::Nop);
        }
    }
    Ok(true)
}

fn resolve_synthetic_accessors(class: &mut ClassDef) {
    let mut accessors: HashMap<String, (bool, String)> = HashMap::new();
    for m in &class.methods {
        if m.modifiers.is_static()
            && m.name.starts_with("access$")
            && let Some(info) = detect_accessor_target(m)
        {
            accessors.insert(format!("{}.{}", class.full_name, m.name), info);
        }
    }
    if accessors.is_empty() {
        return;
    }
    rewrite_accessors_in_class(class, &accessors);
}

fn detect_accessor_target(m: &MethodDef) -> Option<(bool, String)> {
    if m.blocks.len() != 1 {
        return None;
    }
    let insns = &m.blocks[0].insns;
    match insns.as_slice() {
        [ret] if ret.op == Op::Return => {
            if let Some(Operand::Expr(inner)) = ret.operands.first() {
                match inner.op {
                    Op::StaticLoad => {
                        if let OpPayload::Field { target } = &inner.payload {
                            return Some((true, target.clone()));
                        }
                    }
                    Op::FieldLoad => {
                        if let OpPayload::Field { target } = &inner.payload {
                            return Some((false, target.clone()));
                        }
                    }
                    _ => {}
                }
            }
            None
        }
        [load, ret] if ret.op == Op::Return => match load.op {
            Op::StaticLoad => {
                if let OpPayload::Field { target } = &load.payload {
                    Some((true, target.clone()))
                } else {
                    None
                }
            }
            Op::FieldLoad => {
                if let OpPayload::Field { target } = &load.payload {
                    Some((false, target.clone()))
                } else {
                    None
                }
            }
            _ => None,
        },
        _ => None,
    }
}

fn rewrite_accessors_in_class(cls: &mut ClassDef, accessors: &HashMap<String, (bool, String)>) {
    for m in &mut cls.methods {
        for blk in &mut m.blocks {
            for insn in &mut blk.insns {
                rewrite_accessor_insn(insn, accessors);
            }
        }
    }
    for nested in &mut cls.nested {
        rewrite_accessors_in_class(nested, accessors);
    }
}

fn rewrite_accessor_insn(insn: &mut Instruction, accessors: &HashMap<String, (bool, String)>) {
    for op in &mut insn.operands {
        if let Operand::Expr(inner) = op {
            rewrite_accessor_insn(inner, accessors);
        }
    }
    if insn.op == Op::Call
        && let OpPayload::Call { target, .. } = &insn.payload
    {
        let head = target.split('(').next().unwrap_or(target);
        if let Some((is_static, field_name)) = accessors.get(head) {
            if *is_static && insn.operands.is_empty() {
                insn.op = Op::StaticLoad;
                insn.payload = OpPayload::Field {
                    target: field_name.clone(),
                };
            } else if !*is_static && insn.operands.len() == 1 {
                insn.op = Op::FieldLoad;
                insn.payload = OpPayload::Field {
                    target: field_name.clone(),
                };
            }
        }
    }
}

fn extract_const_value(op: &Operand, ty: &ValueType) -> Option<ConstValue> {
    match op {
        Operand::Int(v) => Some(int_to_const(*v, ty)),
        Operand::Str(s) => Some(ConstValue::String(s.clone())),
        Operand::Expr(inner) if inner.op == Op::Const => {
            if let Some(Operand::Int(v)) = inner.operands.first() {
                Some(int_to_const(*v, ty))
            } else {
                None
            }
        }
        Operand::Expr(inner) if inner.op == Op::ConstStr => {
            if let Some(Operand::Str(s)) = inner.operands.first() {
                Some(ConstValue::String(s.clone()))
            } else {
                None
            }
        }
        _ => None,
    }
}

fn int_to_const(v: i64, ty: &ValueType) -> ConstValue {
    if *ty == ValueType::BOOL {
        ConstValue::Bool(v != 0)
    } else if (ty.is_object() || matches!(ty, ValueType::Array(_))) && v == 0 {
        ConstValue::Null
    } else {
        ConstValue::Int(v)
    }
}
