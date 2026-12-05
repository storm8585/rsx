use crate::error::Result;
use crate::ir::{BasicBlock, Instruction, MethodDef, Op, OpPayload, Operand, Reg};
use crate::pass::{Pass, PassScope};
use std::collections::HashMap;

pub struct ExprFoldPass;

type SsaKey = (u16, u32);

impl Pass for ExprFoldPass {
    fn name(&self) -> &str {
        "expr-fold"
    }

    fn scope(&self) -> PassScope {
        PassScope::Method
    }

    fn run_method(&self, method: &mut MethodDef) -> Result<()> {
        if method.blocks.is_empty() {
            return Ok(());
        }

        for block in &mut method.blocks {
            fuse_call_results(&mut block.insns);
            fuse_constructors(&mut block.insns);
            debox_calls(&mut block.insns);
            block.insns.retain(|i| i.op != Op::Nop);
        }

        eliminate_dead_phis(&mut method.blocks);

        let uses = count_uses(&method.blocks);
        for block in &mut method.blocks {
            inline_single_uses(&mut block.insns, &uses);
            block.insns.retain(|i| i.op != Op::Nop);
        }
        inline_cross_block_single_consts(&mut method.blocks, &uses);
        for block in &mut method.blocks {
            block.insns.retain(|i| i.op != Op::Nop);
        }

        Ok(())
    }
}

fn key(r: &Reg) -> Option<SsaKey> {
    r.version.map(|v| (r.index, v))
}

fn fuse_call_results(insns: &mut [Instruction]) {
    let mut i = 0;
    while i + 1 < insns.len() {
        if insns[i].op == Op::Call && insns[i + 1].op == Op::CallResult {
            insns[i].dst = insns[i + 1].dst.take();
            insns[i + 1].op = Op::Nop;
            i += 2;
        } else {
            i += 1;
        }
    }
}

fn uses_reg(operands: &[Operand], target: SsaKey) -> bool {
    operands.iter().any(|op| match op {
        Operand::Reg(r) => key(r) == Some(target),
        Operand::Expr(inner) => uses_reg(&inner.operands, target),
        _ => false,
    })
}

fn fuse_constructors(insns: &mut [Instruction]) {
    for i in 0..insns.len() {
        if insns[i].op != Op::NewObject {
            continue;
        }
        let Some(new_k) = insns[i].dst.as_ref().and_then(key) else {
            continue;
        };
        let mut init_idx = None;
        for (j, cand) in insns.iter().enumerate().skip(i + 1) {
            if cand.op == Op::Call
                && let OpPayload::Call { target, .. } = &cand.payload
                && target.contains(".<init>(")
                && let Some(Operand::Reg(recv)) = cand.operands.first()
                && key(recv) == Some(new_k)
            {
                init_idx = Some(j);
                break;
            }
            if uses_reg(&cand.operands, new_k) {
                break;
            }
        }
        if let Some(j) = init_idx {
            let dst = insns[i].dst.take();
            insns[i].op = Op::Nop;
            insns[j].op = Op::Construct;
            insns[j].dst = dst;
            if !insns[j].operands.is_empty() {
                insns[j].operands.remove(0);
            }
        }
    }
}

fn eliminate_dead_phis(blocks: &mut [BasicBlock]) {
    loop {
        let uses = count_uses(blocks);
        let mut removed = false;
        for block in blocks.iter_mut() {
            for insn in &mut block.insns {
                if insn.op == Op::Phi
                    && let Some(dst) = &insn.dst
                    && let Some(k) = key(dst)
                    && uses.get(&k).copied().unwrap_or(0) == 0
                {
                    insn.op = Op::Nop;
                    removed = true;
                }
            }
            if removed {
                block.insns.retain(|i| i.op != Op::Nop);
            }
        }
        if !removed {
            break;
        }
    }
}

fn debox_calls(insns: &mut [Instruction]) {
    for insn in insns.iter_mut() {
        if insn.op != Op::Call {
            continue;
        }
        let OpPayload::Call { target, .. } = &insn.payload else {
            continue;
        };
        let head = target.split('(').next().unwrap_or(target);
        let is_debox = matches!(
            head,
            "java.lang.Integer.valueOf"
                | "java.lang.Long.valueOf"
                | "java.lang.Boolean.valueOf"
                | "java.lang.Float.valueOf"
                | "java.lang.Double.valueOf"
                | "java.lang.Byte.valueOf"
                | "java.lang.Short.valueOf"
                | "java.lang.Character.valueOf"
                | "java.lang.Number.intValue"
                | "java.lang.Number.longValue"
                | "java.lang.Number.floatValue"
                | "java.lang.Number.doubleValue"
                | "java.lang.Number.byteValue"
                | "java.lang.Number.shortValue"
                | "java.lang.Integer.intValue"
                | "java.lang.Long.longValue"
                | "java.lang.Boolean.booleanValue"
                | "java.lang.Float.floatValue"
                | "java.lang.Double.doubleValue"
                | "java.lang.Byte.byteValue"
                | "java.lang.Short.shortValue"
                | "java.lang.Character.charValue"
        );
        if is_debox && insn.operands.len() == 1 {
            insn.op = Op::Copy;
            insn.payload = OpPayload::None;
        }
    }
}

fn inline_cross_block_single_consts(blocks: &mut [BasicBlock], uses: &HashMap<SsaKey, usize>) {
    let mut single_consts: HashMap<SsaKey, Instruction> = HashMap::new();
    for block in blocks.iter_mut() {
        for insn in &mut block.insns {
            if matches!(insn.op, Op::Const | Op::ConstStr)
                && let Some(dst) = &insn.dst
                && let Some(k) = key(dst)
                && uses.get(&k).copied() == Some(1)
            {
                let producer = std::mem::replace(insn, Instruction::new(Op::Nop, 0));
                single_consts.insert(k, producer);
            }
        }
    }
    if single_consts.is_empty() {
        return;
    }
    for block in blocks.iter_mut() {
        for insn in &mut block.insns {
            replace_const_operands(&mut insn.operands, &mut single_consts);
        }
    }
}

fn replace_const_operands(operands: &mut [Operand], consts: &mut HashMap<SsaKey, Instruction>) {
    for op in operands.iter_mut() {
        match op {
            Operand::Reg(r) => {
                if let Some(k) = key(r)
                    && let Some(producer) = consts.remove(&k)
                {
                    *op = Operand::Expr(Box::new(producer));
                }
            }
            Operand::Expr(inner) => replace_const_operands(&mut inner.operands, consts),
            _ => {}
        }
    }
}

fn count_uses(blocks: &[BasicBlock]) -> HashMap<SsaKey, usize> {
    let mut counts = HashMap::new();
    for block in blocks {
        for insn in &block.insns {
            for op in &insn.operands {
                count_operand_uses(op, &mut counts);
            }
        }
    }
    counts
}

fn count_operand_uses(op: &Operand, counts: &mut HashMap<SsaKey, usize>) {
    match op {
        Operand::Reg(r) => {
            if let Some(k) = key(r) {
                *counts.entry(k).or_insert(0) += 1;
            }
        }
        Operand::Expr(inner) => {
            for arg in &inner.operands {
                count_operand_uses(arg, counts);
            }
        }
        _ => {}
    }
}

fn is_pure_ssa(op: Op) -> bool {
    matches!(
        op,
        Op::Const
            | Op::ConstStr
            | Op::ConstClass
            | Op::Copy
            | Op::Binary
            | Op::Neg
            | Op::Not
            | Op::Cast
    )
}

fn is_ordered_expr(op: Op) -> bool {
    matches!(
        op,
        Op::StaticLoad
            | Op::FieldLoad
            | Op::ArrayLen
            | Op::ArrayLoad
            | Op::InstanceOf
            | Op::CheckCast
            | Op::Call
            | Op::Construct
    )
}

fn record_first_uses(op: &Operand, idx: usize, first_use: &mut HashMap<SsaKey, usize>) {
    match op {
        Operand::Reg(r) => {
            if let Some(k) = key(r) {
                first_use.entry(k).or_insert(idx);
            }
        }
        Operand::Expr(inner) => {
            for arg in &inner.operands {
                record_first_uses(arg, idx, first_use);
            }
        }
        _ => {}
    }
}

fn inline_single_uses(insns: &mut [Instruction], uses: &HashMap<SsaKey, usize>) {
    let mut first_use: HashMap<SsaKey, usize> = HashMap::with_capacity(insns.len());
    for (idx, insn) in insns.iter().enumerate() {
        for op in &insn.operands {
            record_first_uses(op, idx, &mut first_use);
        }
    }

    for i in 0..insns.len() {
        let op = insns[i].op;
        if !is_pure_ssa(op) && !is_ordered_expr(op) {
            continue;
        }
        let Some(dst) = &insns[i].dst else {
            continue;
        };
        let Some(k) = key(dst) else {
            continue;
        };
        if uses.get(&k).copied() != Some(1) {
            continue;
        }

        let Some(&use_idx) = first_use.get(&k) else {
            continue;
        };
        if use_idx <= i {
            continue;
        }

        if is_pure_ssa(op) || use_idx == i + 1 {
            let producer = std::mem::replace(&mut insns[i], Instruction::new(Op::Nop, 0));
            let mut holder = Some(producer);
            replace_reg_with_expr(&mut insns[use_idx].operands, k, &mut holder);
        }
    }
}

fn replace_reg_with_expr(
    operands: &mut [Operand],
    target: SsaKey,
    holder: &mut Option<Instruction>,
) -> bool {
    for op in operands.iter_mut() {
        match op {
            Operand::Reg(r) if key(r) == Some(target) => {
                if let Some(p) = holder.take() {
                    *op = Operand::Expr(Box::new(p));
                    return true;
                }
            }
            Operand::Expr(inner) => {
                if replace_reg_with_expr(&mut inner.operands, target, holder) {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{BinaryOp, BlockId, MethodId, Modifiers, OpPayload, ValueType};

    fn reg(index: u16, version: u32) -> Reg {
        Reg {
            index,
            version: Some(version),
            ty: ValueType::INT,
        }
    }

    #[test]
    fn fuses_call_result_and_inlines_constants() {
        let mut c1 = Instruction::new(Op::Const, 0);
        c1.dst = Some(reg(0, 1));
        c1.operands.push(Operand::Int(40));

        let mut c2 = Instruction::new(Op::Const, 1);
        c2.dst = Some(reg(1, 1));
        c2.operands.push(Operand::Int(2));

        let mut add = Instruction::new(Op::Binary, 2);
        add.payload = OpPayload::Binary(BinaryOp::Add);
        add.dst = Some(reg(2, 1));
        add.operands.push(Operand::Reg(reg(0, 1)));
        add.operands.push(Operand::Reg(reg(1, 1)));

        let mut ret = Instruction::new(Op::Return, 3);
        ret.operands.push(Operand::Reg(reg(2, 1)));

        let mut m = MethodDef::new(MethodId(0), "test".into(), Modifiers::PUBLIC);
        let mut blk = BasicBlock::new(BlockId(0), 0);
        blk.insns = vec![c1, c2, add, ret];
        m.blocks.push(blk);

        ExprFoldPass.run_method(&mut m).unwrap();
        assert_eq!(m.blocks[0].insns.len(), 1);
        assert_eq!(m.blocks[0].insns[0].op, Op::Return);
        assert!(matches!(m.blocks[0].insns[0].operands[0], Operand::Expr(_)));
    }

    #[test]
    fn chains_nested_single_use_and_keeps_multi_use() {
        // v0_1 = 10 (used twice -> NOT inlined)
        // v1_1 = 20 (single use -> inlined into add)
        // v2_1 = v0_1 + v1_1 (single use -> inlined into mul)
        // v3_1 = v2_1 * v0_1 (single use -> inlined into ret)
        // return v3_1
        let mut c0 = Instruction::new(Op::Const, 0);
        c0.dst = Some(reg(0, 1));
        c0.operands.push(Operand::Int(10));

        let mut c1 = Instruction::new(Op::Const, 1);
        c1.dst = Some(reg(1, 1));
        c1.operands.push(Operand::Int(20));

        let mut add = Instruction::new(Op::Binary, 2);
        add.payload = OpPayload::Binary(BinaryOp::Add);
        add.dst = Some(reg(2, 1));
        add.operands.push(Operand::Reg(reg(0, 1)));
        add.operands.push(Operand::Reg(reg(1, 1)));

        let mut mul = Instruction::new(Op::Binary, 3);
        mul.payload = OpPayload::Binary(BinaryOp::Mul);
        mul.dst = Some(reg(3, 1));
        mul.operands.push(Operand::Reg(reg(2, 1)));
        mul.operands.push(Operand::Reg(reg(0, 1)));

        let mut ret = Instruction::new(Op::Return, 4);
        ret.operands.push(Operand::Reg(reg(3, 1)));

        let mut m = MethodDef::new(MethodId(0), "test".into(), Modifiers::PUBLIC);
        let mut blk = BasicBlock::new(BlockId(0), 0);
        blk.insns = vec![c0, c1, add, mul, ret];
        m.blocks.push(blk);

        ExprFoldPass.run_method(&mut m).unwrap();
        assert_eq!(m.blocks[0].insns.len(), 2);
        assert_eq!(m.blocks[0].insns[0].op, Op::Const);
        assert_eq!(m.blocks[0].insns[1].op, Op::Return);
        assert!(matches!(m.blocks[0].insns[1].operands[0], Operand::Expr(_)));
    }
}
