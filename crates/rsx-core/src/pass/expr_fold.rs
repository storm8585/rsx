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
        }

        let uses = count_uses(&method.blocks);
        for block in &mut method.blocks {
            inline_single_uses(&mut block.insns, &uses);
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

fn fuse_constructors(insns: &mut [Instruction]) {
    let mut i = 0;
    while i + 1 < insns.len() {
        let can_fuse = if insns[i].op == Op::NewObject
            && insns[i + 1].op == Op::Call
            && let Some(new_dst) = &insns[i].dst
            && let Some(new_k) = key(new_dst)
            && let OpPayload::Call { target, .. } = &insns[i + 1].payload
            && target.contains(".<init>(")
            && let Some(Operand::Reg(recv)) = insns[i + 1].operands.first()
        {
            key(recv) == Some(new_k)
        } else {
            false
        };

        if can_fuse {
            let dst = insns[i].dst.take();
            insns[i].op = Op::Nop;
            insns[i + 1].op = Op::Construct;
            insns[i + 1].dst = dst;
            if !insns[i + 1].operands.is_empty() {
                insns[i + 1].operands.remove(0);
            }
            i += 2;
        } else {
            i += 1;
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

fn inline_single_uses(insns: &mut [Instruction], uses: &HashMap<SsaKey, usize>) {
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

        let target_idx = if is_pure_ssa(op) {
            (i + 1..insns.len())
                .find(|&j| insns[j].op != Op::Nop && contains_reg(&insns[j].operands, k))
        } else {
            (i + 1..insns.len())
                .find(|&j| insns[j].op != Op::Nop)
                .filter(|&j| contains_reg(&insns[j].operands, k))
        };

        if let Some(j) = target_idx {
            let producer = std::mem::replace(&mut insns[i], Instruction::new(Op::Nop, 0));
            replace_reg_with_expr(&mut insns[j].operands, k, producer);
        }
    }
}

fn contains_reg(operands: &[Operand], target: SsaKey) -> bool {
    operands.iter().any(|op| match op {
        Operand::Reg(r) => key(r) == Some(target),
        Operand::Expr(inner) => contains_reg(&inner.operands, target),
        _ => false,
    })
}

fn replace_reg_with_expr(operands: &mut [Operand], target: SsaKey, producer: Instruction) -> bool {
    let mut holder = Some(producer);
    for op in operands.iter_mut() {
        match op {
            Operand::Reg(r) if key(r) == Some(target) => {
                if let Some(p) = holder.take() {
                    *op = Operand::Expr(Box::new(p));
                    return true;
                }
            }
            Operand::Expr(inner) => {
                if contains_reg(&inner.operands, target)
                    && let Some(p) = holder.take()
                {
                    return replace_reg_with_expr(&mut inner.operands, target, p);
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
}
