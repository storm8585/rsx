use crate::error::Result;
use crate::ir::{BasicBlock, BlockId, Instruction, MethodDef, Op, OpPayload, Operand, TryRange};
use crate::pass::{Pass, PassScope};
use std::collections::{BTreeSet, HashMap};

pub struct BlockSplitterPass;

impl Pass for BlockSplitterPass {
    fn name(&self) -> &str {
        "block-splitter"
    }

    fn scope(&self) -> PassScope {
        PassScope::Method
    }

    fn run_method(&self, method: &mut MethodDef) -> Result<()> {
        if method.blocks.is_empty() || method.blocks[0].insns.is_empty() {
            return Ok(());
        }

        let insns = std::mem::take(&mut method.blocks[0].insns);
        let leaders = collect_leaders(&insns, &method.tries);

        let mut offset_to_block = HashMap::with_capacity(leaders.len());
        let mut blocks = Vec::with_capacity(leaders.len());
        for (idx, &off) in leaders.iter().enumerate() {
            let id = BlockId(idx as u32);
            offset_to_block.insert(off, id);
            blocks.push(BasicBlock::new(id, off));
        }

        let mut cur = 0usize;
        for insn in insns {
            if let Some(&id) = offset_to_block.get(&insn.offset) {
                cur = id.0 as usize;
            }
            blocks[cur].insns.push(insn);
        }

        connect_edges(&mut blocks, &offset_to_block, &method.tries);

        method.entry = Some(BlockId(0));
        method.blocks = blocks;
        Ok(())
    }
}

fn collect_leaders(insns: &[Instruction], tries: &[TryRange]) -> BTreeSet<u32> {
    let mut leaders = BTreeSet::new();
    if let Some(first) = insns.first() {
        leaders.insert(first.offset);
    }

    for tr in tries {
        leaders.insert(tr.start_offset);
        for h in &tr.handlers {
            leaders.insert(h.handler_offset);
        }
    }

    for (i, insn) in insns.iter().enumerate() {
        let next_off = insns.get(i + 1).map(|n| n.offset);
        match insn.op {
            Op::Jump => {
                if let Some(Operand::Int(target)) = insn.operands.first() {
                    leaders.insert(*target as u32);
                }
                if let Some(next) = next_off {
                    leaders.insert(next);
                }
            }
            Op::Branch => {
                if let Some(Operand::Int(target)) = insn.operands.get(2) {
                    leaders.insert(*target as u32);
                }
                if let Some(next) = next_off {
                    leaders.insert(next);
                }
            }
            Op::Switch => {
                if let OpPayload::Switch { targets, .. } = &insn.payload {
                    for &t in targets {
                        leaders.insert(t);
                    }
                }
                if let Some(next) = next_off {
                    leaders.insert(next);
                }
            }
            Op::Return | Op::Throw => {
                if let Some(next) = next_off {
                    leaders.insert(next);
                }
            }
            _ => {}
        }
    }

    leaders
}

fn connect_edges(
    blocks: &mut [BasicBlock],
    offset_to_block: &HashMap<u32, BlockId>,
    tries: &[TryRange],
) {
    let count = blocks.len();
    let mut edges: Vec<(usize, usize)> = Vec::new();

    for (i, block) in blocks.iter().enumerate() {
        for tr in tries {
            if block.start_offset >= tr.start_offset && block.start_offset < tr.end_offset {
                for h in &tr.handlers {
                    if let Some(&dst) = offset_to_block.get(&h.handler_offset) {
                        edges.push((i, dst.0 as usize));
                    }
                }
            }
        }
        let Some(last) = block.insns.last() else {
            if i + 1 < count {
                edges.push((i, i + 1));
            }
            continue;
        };

        match last.op {
            Op::Jump => {
                if let Some(Operand::Int(target)) = last.operands.first()
                    && let Some(&dst) = offset_to_block.get(&(*target as u32))
                {
                    edges.push((i, dst.0 as usize));
                }
            }
            Op::Branch => {
                if let Some(Operand::Int(target)) = last.operands.get(2)
                    && let Some(&dst) = offset_to_block.get(&(*target as u32))
                {
                    edges.push((i, dst.0 as usize));
                }
                if i + 1 < count {
                    edges.push((i, i + 1));
                }
            }
            Op::Switch => {
                if let OpPayload::Switch { targets, .. } = &last.payload {
                    for &t in targets {
                        if let Some(&dst) = offset_to_block.get(&t) {
                            edges.push((i, dst.0 as usize));
                        }
                    }
                }
                if i + 1 < count {
                    edges.push((i, i + 1));
                }
            }
            Op::Return | Op::Throw => {}
            _ => {
                if i + 1 < count {
                    edges.push((i, i + 1));
                }
            }
        }
    }

    for (from, to) in edges {
        let to_id = BlockId(to as u32);
        let from_id = BlockId(from as u32);
        if !blocks[from].succs.contains(&to_id) {
            blocks[from].succs.push(to_id);
        }
        if !blocks[to].preds.contains(&from_id) {
            blocks[to].preds.push(from_id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{Cond, MethodId, Modifiers};

    fn make_method(insns: Vec<Instruction>) -> MethodDef {
        let mut m = MethodDef::new(MethodId(0), "test".into(), Modifiers::PUBLIC);
        let mut b = BasicBlock::new(BlockId(0), 0);
        b.insns = insns;
        m.blocks.push(b);
        m
    }

    #[test]
    fn splits_diamond_cfg() {
        let mut br = Instruction::new(Op::Branch, 0);
        br.payload = OpPayload::Cond(Cond::Eq);
        br.operands.push(Operand::Int(0));
        br.operands.push(Operand::Int(0));
        br.operands.push(Operand::Int(4));

        let c1 = Instruction::new(Op::Const, 2);
        let mut jmp = Instruction::new(Op::Jump, 3);
        jmp.operands.push(Operand::Int(5));

        let c2 = Instruction::new(Op::Const, 4);
        let ret = Instruction::new(Op::Return, 5);

        let mut m = make_method(vec![br, c1, jmp, c2, ret]);
        BlockSplitterPass.run_method(&mut m).unwrap();

        assert_eq!(m.blocks.len(), 4);
        assert_eq!(m.blocks[0].succs.as_slice(), &[BlockId(2), BlockId(1)]);
        assert_eq!(m.blocks[1].succs.as_slice(), &[BlockId(3)]);
        assert_eq!(m.blocks[2].succs.as_slice(), &[BlockId(3)]);
        assert_eq!(m.blocks[3].preds.as_slice(), &[BlockId(1), BlockId(2)]);
        assert!(m.blocks[3].succs.is_empty());
    }

    #[test]
    fn splits_back_edge_loop() {
        let c0 = Instruction::new(Op::Const, 0);
        let mut br = Instruction::new(Op::Branch, 1);
        br.payload = OpPayload::Cond(Cond::Lt);
        br.operands.push(Operand::Int(0));
        br.operands.push(Operand::Int(1));
        br.operands.push(Operand::Int(1));
        let ret = Instruction::new(Op::Return, 3);

        let mut m = make_method(vec![c0, br, ret]);
        BlockSplitterPass.run_method(&mut m).unwrap();

        assert_eq!(m.blocks.len(), 3);
        assert_eq!(m.blocks[0].succs.as_slice(), &[BlockId(1)]);
        assert_eq!(m.blocks[1].succs.as_slice(), &[BlockId(1), BlockId(2)]);
        assert_eq!(m.blocks[1].preds.as_slice(), &[BlockId(0), BlockId(1)]);
    }
}
