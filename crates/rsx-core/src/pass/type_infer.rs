use crate::error::Result;
use crate::ir::{BasicBlock, Instruction, MethodDef, Op, OpPayload, Operand, Reg, ValueType};
use crate::pass::{Pass, PassScope};
use std::collections::{HashMap, HashSet};

pub struct TypeInferPass;

type SsaKey = (u16, u32);

impl Pass for TypeInferPass {
    fn name(&self) -> &str {
        "type-infer"
    }

    fn scope(&self) -> PassScope {
        PassScope::Method
    }

    fn run_method(&self, method: &mut MethodDef) -> Result<()> {
        if method.blocks.is_empty() {
            return Ok(());
        }

        let mut int_consts: HashSet<SsaKey> = HashSet::new();
        let mut long_consts: HashSet<SsaKey> = HashSet::new();
        let mut zero_consts: HashSet<SsaKey> = HashSet::new();
        for blk in &method.blocks {
            for insn in &blk.insns {
                if insn.op == Op::Const
                    && let Some(dst) = &insn.dst
                    && let Some(k) = key(dst)
                    && let Some(Operand::Int(v)) = insn.operands.first()
                {
                    if *v == 0 {
                        zero_consts.insert(k);
                    }
                    if dst.ty == ValueType::INT {
                        int_consts.insert(k);
                    } else if dst.ty == ValueType::LONG {
                        long_consts.insert(k);
                    }
                }
            }
        }

        let mut types: HashMap<SsaKey, ValueType> = HashMap::new();
        for (reg_idx, param_idx) in method.param_reg_map() {
            if let Some(p_idx) = param_idx
                && let Some(ty) = method.param_types.get(p_idx)
            {
                record_type(
                    &mut types,
                    (reg_idx, 0),
                    ty.clone(),
                    &zero_consts,
                    &int_consts,
                    &long_consts,
                );
            }
        }
        seed_types(
            &method.blocks,
            &method.return_type,
            &mut types,
            &zero_consts,
            &int_consts,
            &long_consts,
        );

        for _ in 0..8 {
            if !propagate_step(
                &method.blocks,
                &mut types,
                &zero_consts,
                &int_consts,
                &long_consts,
            ) {
                break;
            }
        }

        apply_types(&mut method.blocks, &types);
        Ok(())
    }
}

fn key(r: &Reg) -> Option<SsaKey> {
    r.version.map(|v| (r.index, v))
}

fn is_concrete(ty: &ValueType) -> bool {
    !ty.is_unresolved() && *ty != ValueType::VOID
}

fn is_ref_or_bool(ty: &ValueType) -> bool {
    ty.is_object() || matches!(ty, ValueType::Array(_)) || *ty == ValueType::BOOL
}

fn record_type(
    types: &mut HashMap<SsaKey, ValueType>,
    k: SsaKey,
    ty: ValueType,
    zero_consts: &HashSet<SsaKey>,
    int_consts: &HashSet<SsaKey>,
    long_consts: &HashSet<SsaKey>,
) -> bool {
    if !is_concrete(&ty) {
        return false;
    }
    match types.get(&k) {
        Some(existing) if existing == &ty => false,
        Some(existing)
            if *existing == ValueType::INT
                && ((zero_consts.contains(&k) && is_ref_or_bool(&ty))
                    || (int_consts.contains(&k) && ty == ValueType::FLOAT)) =>
        {
            types.insert(k, ty);
            true
        }
        Some(existing)
            if *existing == ValueType::LONG
                && long_consts.contains(&k)
                && ty == ValueType::DOUBLE =>
        {
            types.insert(k, ty);
            true
        }
        Some(existing) if is_concrete(existing) => false,
        _ => {
            types.insert(k, ty);
            true
        }
    }
}

fn seed_types(
    blocks: &[BasicBlock],
    ret_type: &ValueType,
    types: &mut HashMap<SsaKey, ValueType>,
    zero_consts: &HashSet<SsaKey>,
    int_consts: &HashSet<SsaKey>,
    long_consts: &HashSet<SsaKey>,
) {
    for block in blocks {
        let mut last_call_ret: Option<ValueType> = None;
        for insn in &block.insns {
            if let OpPayload::Call { ret_type: rt, .. } = &insn.payload {
                if insn.op == Op::Call {
                    if let Some(dst) = &insn.dst
                        && let Some(k) = key(dst)
                        && is_concrete(rt)
                    {
                        record_type(types, k, rt.clone(), zero_consts, int_consts, long_consts);
                    }
                    last_call_ret = is_concrete(rt).then(|| rt.clone());
                }
            } else if insn.op == Op::CallResult {
                if let (Some(dst), Some(rt)) = (&insn.dst, last_call_ret.take())
                    && let Some(k) = key(dst)
                {
                    record_type(types, k, rt, zero_consts, int_consts, long_consts);
                }
            } else {
                last_call_ret = None;
            }

            if let Some(dst) = &insn.dst
                && let Some(k) = key(dst)
                && is_concrete(&dst.ty)
            {
                record_type(
                    types,
                    k,
                    dst.ty.clone(),
                    zero_consts,
                    int_consts,
                    long_consts,
                );
            }
            for op in &insn.operands {
                if let Operand::Reg(r) = op
                    && let Some(k) = key(r)
                    && is_concrete(&r.ty)
                {
                    record_type(types, k, r.ty.clone(), zero_consts, int_consts, long_consts);
                }
            }
            if insn.op == Op::Return
                && is_concrete(ret_type)
                && let Some(Operand::Reg(r)) = insn.operands.first()
                && let Some(k) = key(r)
            {
                record_type(
                    types,
                    k,
                    ret_type.clone(),
                    zero_consts,
                    int_consts,
                    long_consts,
                );
            }
        }
    }
}

fn propagate_step(
    blocks: &[BasicBlock],
    types: &mut HashMap<SsaKey, ValueType>,
    zero_consts: &HashSet<SsaKey>,
    int_consts: &HashSet<SsaKey>,
    long_consts: &HashSet<SsaKey>,
) -> bool {
    let mut changed = false;

    for block in blocks {
        for insn in &block.insns {
            match insn.op {
                Op::Copy => {
                    if let (Some(dst), Some(Operand::Reg(src))) = (&insn.dst, insn.operands.first())
                        && let (Some(dk), Some(sk)) = (key(dst), key(src))
                    {
                        if let Some(st) = types.get(&sk).cloned() {
                            changed |=
                                record_type(types, dk, st, zero_consts, int_consts, long_consts);
                        } else if let Some(dt) = types.get(&dk).cloned() {
                            changed |=
                                record_type(types, sk, dt, zero_consts, int_consts, long_consts);
                        }
                    }
                }
                Op::Phi => {
                    if let Some(dst) = &insn.dst
                        && let Some(dk) = key(dst)
                    {
                        if let Some(merged) = unify_phi_operands(&insn.operands, types) {
                            changed |= record_type(
                                types,
                                dk,
                                merged,
                                zero_consts,
                                int_consts,
                                long_consts,
                            );
                        }
                        if let Some(dt) = types.get(&dk).cloned() {
                            for op in &insn.operands {
                                if let Operand::Reg(r) = op
                                    && let Some(rk) = key(r)
                                {
                                    changed |= record_type(
                                        types,
                                        rk,
                                        dt.clone(),
                                        zero_consts,
                                        int_consts,
                                        long_consts,
                                    );
                                }
                            }
                        }
                    }
                }
                Op::Binary => {
                    if let Some(dst) = &insn.dst
                        && let Some(dk) = key(dst)
                    {
                        if let Some(dt) = types.get(&dk).cloned() {
                            for op in &insn.operands {
                                if let Operand::Reg(r) = op
                                    && let Some(rk) = key(r)
                                {
                                    changed |= record_type(
                                        types,
                                        rk,
                                        dt.clone(),
                                        zero_consts,
                                        int_consts,
                                        long_consts,
                                    );
                                }
                            }
                        } else {
                            for op in &insn.operands {
                                if let Operand::Reg(r) = op
                                    && let Some(rk) = key(r)
                                    && let Some(rt) = types.get(&rk).cloned()
                                {
                                    changed |= record_type(
                                        types,
                                        dk,
                                        rt,
                                        zero_consts,
                                        int_consts,
                                        long_consts,
                                    );
                                    break;
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }

    changed
}

fn unify_phi_operands(
    operands: &[Operand],
    types: &HashMap<SsaKey, ValueType>,
) -> Option<ValueType> {
    let mut candidate: Option<ValueType> = None;
    for op in operands {
        let Operand::Reg(r) = op else {
            continue;
        };
        let Some(k) = key(r) else {
            continue;
        };
        let Some(ty) = types.get(&k) else {
            continue;
        };
        if !is_concrete(ty) {
            continue;
        }
        match &candidate {
            None => candidate = Some(ty.clone()),
            Some(prev) if prev == ty => {}
            Some(prev) if prev.is_object() && ty.is_object() => {
                candidate = Some(ValueType::object("java.lang.Object"));
            }
            Some(_) => return None,
        }
    }
    candidate
}

fn apply_types(blocks: &mut [BasicBlock], types: &HashMap<SsaKey, ValueType>) {
    for block in blocks {
        for insn in &mut block.insns {
            apply_insn(insn, types);
        }
    }
}

fn apply_insn(insn: &mut Instruction, types: &HashMap<SsaKey, ValueType>) {
    if let Some(dst) = &mut insn.dst
        && let Some(k) = key(dst)
        && let Some(ty) = types.get(&k)
    {
        dst.ty = ty.clone();
    }
    for op in &mut insn.operands {
        match op {
            Operand::Reg(r) => {
                if let Some(k) = key(r)
                    && let Some(ty) = types.get(&k)
                {
                    r.ty = ty.clone();
                }
            }
            Operand::Expr(inner) => apply_insn(inner, types),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{BlockId, Cond, MethodId, Modifiers, OpPayload};
    use crate::pass::block_splitter::BlockSplitterPass;
    use crate::pass::dom_tree::DomTreePass;
    use crate::pass::ssa::SsaPass;

    fn run_all(insns: Vec<Instruction>, ret_type: ValueType) -> MethodDef {
        let mut m = MethodDef::new(MethodId(0), "test".into(), Modifiers::PUBLIC);
        m.return_type = ret_type;
        let mut b = BasicBlock::new(BlockId(0), 0);
        b.insns = insns;
        m.blocks.push(b);
        BlockSplitterPass.run_method(&mut m).unwrap();
        DomTreePass.run_method(&mut m).unwrap();
        SsaPass.run_method(&mut m).unwrap();
        TypeInferPass.run_method(&mut m).unwrap();
        m
    }

    fn void_reg(index: u16) -> Reg {
        Reg {
            index,
            version: None,
            ty: ValueType::VOID,
        }
    }

    #[test]
    fn propagates_string_through_copy_and_phi() {
        let mut br = Instruction::new(Op::Branch, 0);
        br.payload = OpPayload::Cond(Cond::Eq);
        br.operands.push(Operand::Reg(void_reg(0)));
        br.operands.push(Operand::Int(0));
        br.operands.push(Operand::Int(4));

        let mut s1 = Instruction::new(Op::ConstStr, 2);
        s1.dst = Some(Reg {
            index: 1,
            version: None,
            ty: ValueType::object("java.lang.String"),
        });
        s1.operands.push(Operand::Str("a".into()));

        let mut jmp = Instruction::new(Op::Jump, 3);
        jmp.operands.push(Operand::Int(5));

        let mut s2 = Instruction::new(Op::ConstStr, 4);
        s2.dst = Some(Reg {
            index: 1,
            version: None,
            ty: ValueType::object("java.lang.String"),
        });
        s2.operands.push(Operand::Str("b".into()));

        let mut copy = Instruction::new(Op::Copy, 5);
        copy.dst = Some(void_reg(2));
        copy.operands.push(Operand::Reg(void_reg(1)));

        let mut ret = Instruction::new(Op::Return, 6);
        ret.operands.push(Operand::Reg(void_reg(2)));

        let m = run_all(
            vec![br, s1, jmp, s2, copy, ret],
            ValueType::object("java.lang.String"),
        );

        let phi = &m.blocks[3].insns[0];
        assert_eq!(phi.op, Op::Phi);
        assert_eq!(
            phi.dst.as_ref().unwrap().ty,
            ValueType::object("java.lang.String")
        );
        let ret_insn = &m.blocks[3].insns[2];
        assert_eq!(
            ret_insn.operands[0],
            Operand::Reg(Reg {
                index: 2,
                version: Some(1),
                ty: ValueType::object("java.lang.String"),
            })
        );
    }

    #[test]
    fn infers_operand_type_backward_from_return() {
        let mut copy = Instruction::new(Op::Copy, 0);
        copy.dst = Some(void_reg(1));
        copy.operands.push(Operand::Reg(void_reg(0)));

        let mut ret = Instruction::new(Op::Return, 1);
        ret.operands.push(Operand::Reg(void_reg(1)));

        let m = run_all(vec![copy, ret], ValueType::BOOL);
        assert_eq!(
            m.blocks[0].insns[0].dst.as_ref().unwrap().ty,
            ValueType::BOOL
        );
        assert_eq!(
            m.blocks[0].insns[0].operands[0],
            Operand::Reg(Reg {
                index: 0,
                version: Some(0),
                ty: ValueType::BOOL,
            })
        );
    }

    #[test]
    fn infers_call_result_type_from_call_payload() {
        let mut call = Instruction::new(Op::Call, 0);
        call.payload = OpPayload::Call {
            target: "Foo.bar(): java.lang.String".into(),
            kind: crate::ir::CallKind::Static,
            ret_type: ValueType::object("java.lang.String"),
            param_types: Vec::new(),
        };
        let mut res = Instruction::new(Op::CallResult, 3);
        res.dst = Some(void_reg(0));

        let m = run_all(vec![call, res], ValueType::VOID);
        assert_eq!(
            m.blocks[0].insns[1].dst.as_ref().unwrap().ty,
            ValueType::object("java.lang.String")
        );
    }
}
