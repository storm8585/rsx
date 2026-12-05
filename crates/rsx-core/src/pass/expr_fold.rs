use crate::error::Result;
use crate::ir::{BasicBlock, Instruction, MethodDef, Op, OpPayload, Operand, Reg, TryRange};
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
        fuse_cross_block_constructors(&mut method.blocks, &method.tries);
        for block in &mut method.blocks {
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

fn has_side_effect(insn: &Instruction) -> bool {
    matches!(
        insn.op,
        Op::Call
            | Op::Construct
            | Op::FieldStore
            | Op::StaticStore
            | Op::ArrayStore
            | Op::Throw
            | Op::MonitorEnter
            | Op::MonitorExit
            | Op::Return
    )
}

fn active_try_ranges(offset: u32, tries: &[TryRange]) -> Vec<usize> {
    tries
        .iter()
        .enumerate()
        .filter(|(_, t)| offset >= t.start_offset && offset < t.end_offset)
        .map(|(idx, _)| idx)
        .collect()
}

fn intermediate_blocks_safe(
    blocks: &[BasicBlock],
    b0: usize,
    b1: usize,
    new_k: SsaKey,
    base_tries: &[usize],
    tries: &[TryRange],
) -> bool {
    use std::collections::{HashSet, VecDeque};

    let mut visited = HashSet::new();
    let mut queue = VecDeque::new();
    for &succ in &blocks[b0].succs {
        queue.push_back(succ.0 as usize);
    }

    let mut reached_b1 = false;
    while let Some(cur) = queue.pop_front() {
        if cur == b1 {
            reached_b1 = true;
            continue;
        }
        if cur == b0 || !visited.insert(cur) {
            return false;
        }
        let Some(blk) = blocks.get(cur) else {
            return false;
        };
        if active_try_ranges(blk.start_offset, tries) != base_tries {
            return false;
        }
        if blk
            .insns
            .iter()
            .any(|insn| has_side_effect(insn) || uses_reg(&insn.operands, new_k))
        {
            return false;
        }
        for &succ in &blk.succs {
            queue.push_back(succ.0 as usize);
        }
    }
    reached_b1
}

fn fuse_cross_block_constructors(blocks: &mut [BasicBlock], tries: &[TryRange]) {
    let mut new_sites = Vec::new();
    for (b0, block) in blocks.iter().enumerate() {
        for (i0, insn) in block.insns.iter().enumerate() {
            if insn.op == Op::NewObject
                && let Some(k) = insn.dst.as_ref().and_then(key)
            {
                new_sites.push((b0, i0, k));
            }
        }
    }

    for (b0, i0, new_k) in new_sites {
        if blocks[b0].insns[i0].op != Op::NewObject {
            continue;
        }
        if blocks[b0].insns[i0 + 1..]
            .iter()
            .any(|insn| uses_reg(&insn.operands, new_k) || has_side_effect(insn))
        {
            continue;
        }

        let mut init_sites = Vec::new();
        for (b1, block) in blocks.iter().enumerate() {
            if b1 == b0 {
                continue;
            }
            for (j1, cand) in block.insns.iter().enumerate() {
                if cand.op == Op::Call
                    && let OpPayload::Call { target, .. } = &cand.payload
                    && target.contains(".<init>(")
                    && let Some(Operand::Reg(recv)) = cand.operands.first()
                    && key(recv) == Some(new_k)
                {
                    init_sites.push((b1, j1));
                }
            }
        }

        if init_sites.len() != 1 {
            continue;
        }
        let (b1, j1) = init_sites[0];
        let base_tries = active_try_ranges(blocks[b0].start_offset, tries);
        if active_try_ranges(blocks[b1].start_offset, tries) != base_tries {
            continue;
        }
        if blocks[b1].insns[..j1]
            .iter()
            .any(|insn| uses_reg(&insn.operands, new_k) || has_side_effect(insn))
        {
            continue;
        }
        if !intermediate_blocks_safe(blocks, b0, b1, new_k, &base_tries, tries) {
            continue;
        }

        let dst = blocks[b0].insns[i0].dst.take();
        blocks[b0].insns[i0].op = Op::Nop;
        blocks[b1].insns[j1].op = Op::Construct;
        blocks[b1].insns[j1].dst = dst;
        if !blocks[b1].insns[j1].operands.is_empty() {
            blocks[b1].insns[j1].operands.remove(0);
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

    #[test]
    fn fuses_cross_block_new_object_and_init() {
        use crate::ir::CallKind;

        let obj_ty = ValueType::object("com.example.HomeUiState");
        let obj_reg = Reg {
            index: 0,
            version: Some(1),
            ty: obj_ty.clone(),
        };

        let mut new_obj = Instruction::new(Op::NewObject, 0);
        new_obj.dst = Some(obj_reg.clone());

        let mut blk0 = BasicBlock::new(BlockId(0), 0);
        blk0.insns = vec![new_obj];
        blk0.succs = vec![BlockId(1)].into();

        let mut arg_c = Instruction::new(Op::Const, 1);
        arg_c.dst = Some(reg(1, 1));
        arg_c.operands.push(Operand::Int(42));

        let mut init_call = Instruction::new(Op::Call, 2);
        init_call.payload = OpPayload::Call {
            target: "com.example.HomeUiState.<init>(int): void".into(),
            kind: CallKind::Direct,
            ret_type: ValueType::VOID,
            param_types: vec![ValueType::INT],
        };
        init_call.operands.push(Operand::Reg(obj_reg.clone()));
        init_call.operands.push(Operand::Reg(reg(1, 1)));

        let mut ret = Instruction::new(Op::Return, 3);
        ret.operands.push(Operand::Reg(obj_reg));

        let mut blk1 = BasicBlock::new(BlockId(1), 4);
        blk1.preds = vec![BlockId(0)].into();
        blk1.insns = vec![arg_c, init_call, ret];

        let mut m = MethodDef::new(MethodId(0), "build".into(), Modifiers::PUBLIC);
        m.blocks = vec![blk0, blk1];

        ExprFoldPass.run_method(&mut m).unwrap();
        assert!(
            m.blocks[0].insns.is_empty(),
            "NewObject should be removed from block 0"
        );
        assert_eq!(m.blocks[1].insns[0].op, Op::Return);
        let Operand::Expr(ctor) = &m.blocks[1].insns[0].operands[0] else {
            panic!(
                "expected Return(Construct(...)), got {:?}",
                m.blocks[1].insns
            );
        };
        assert_eq!(ctor.op, Op::Construct);
        assert_eq!(ctor.operands.len(), 1);
    }

    #[test]
    fn does_not_fold_copy_into_phi_for_swap_loop() {
        // Loop swap: a_next = Copy(b_phi); b_next = Copy(a_phi)
        // Folding Copy into Phi would turn `a = b; b = a` into clobbered sequential copies.
        let mut phi_a = Instruction::new(Op::Phi, 0);
        phi_a.dst = Some(reg(0, 1));
        phi_a.operands = vec![Operand::Reg(reg(0, 0)), Operand::Reg(reg(2, 1))].into();

        let mut phi_b = Instruction::new(Op::Phi, 1);
        phi_b.dst = Some(reg(1, 1));
        phi_b.operands = vec![Operand::Reg(reg(1, 0)), Operand::Reg(reg(3, 1))].into();

        let mut blk0 = BasicBlock::new(BlockId(0), 0);
        blk0.preds = vec![BlockId(0), BlockId(1)].into();
        blk0.succs = vec![BlockId(1)].into();
        blk0.insns = vec![phi_a, phi_b];

        let mut copy_a = Instruction::new(Op::Copy, 2);
        copy_a.dst = Some(reg(2, 1));
        copy_a.operands.push(Operand::Reg(reg(1, 1)));

        let mut copy_b = Instruction::new(Op::Copy, 3);
        copy_b.dst = Some(reg(3, 1));
        copy_b.operands.push(Operand::Reg(reg(0, 1)));

        let mut blk1 = BasicBlock::new(BlockId(1), 4);
        blk1.preds = vec![BlockId(0)].into();
        blk1.succs = vec![BlockId(0)].into();
        blk1.insns = vec![copy_a, copy_b];

        let mut m = MethodDef::new(MethodId(0), "swap".into(), Modifiers::PUBLIC);
        m.blocks = vec![blk0, blk1];

        ExprFoldPass.run_method(&mut m).unwrap();
        // Both Copy instructions in block 1 must remain intact so Phi edges don't clobber each other.
        assert_eq!(m.blocks[1].insns.len(), 2);
        assert_eq!(m.blocks[0].insns[0].operands[1], Operand::Reg(reg(2, 1)));
        assert_eq!(m.blocks[0].insns[1].operands[1], Operand::Reg(reg(3, 1)));
    }

    #[test]
    fn skips_cross_block_constructor_fusion_across_side_effect_or_try() {
        use crate::ir::CallKind;

        let obj_ty = ValueType::object("com.example.HomeUiState");
        let obj_reg = Reg {
            index: 0,
            version: Some(1),
            ty: obj_ty.clone(),
        };

        let mut new_obj = Instruction::new(Op::NewObject, 0);
        new_obj.dst = Some(obj_reg.clone());

        let mut blk0 = BasicBlock::new(BlockId(0), 0);
        blk0.insns = vec![new_obj];
        blk0.succs = vec![BlockId(1)].into();

        let mut side_call = Instruction::new(Op::Call, 2);
        side_call.payload = OpPayload::Call {
            target: "com.example.Logger.log(): void".into(),
            kind: CallKind::Static,
            ret_type: ValueType::VOID,
            param_types: Vec::new(),
        };

        let mut init_call = Instruction::new(Op::Call, 4);
        init_call.payload = OpPayload::Call {
            target: "com.example.HomeUiState.<init>(): void".into(),
            kind: CallKind::Direct,
            ret_type: ValueType::VOID,
            param_types: Vec::new(),
        };
        init_call.operands.push(Operand::Reg(obj_reg));

        let mut blk1 = BasicBlock::new(BlockId(1), 2);
        blk1.preds = vec![BlockId(0)].into();
        blk1.insns = vec![side_call, init_call];

        let mut m = MethodDef::new(MethodId(0), "sideEffect".into(), Modifiers::PUBLIC);
        m.blocks = vec![blk0, blk1];

        ExprFoldPass.run_method(&mut m).unwrap();
        assert_eq!(m.blocks[0].insns.len(), 1);
        assert_eq!(m.blocks[0].insns[0].op, Op::NewObject);
    }
}
