use crate::error::Result;
use crate::ir::{BasicBlock, BlockId, MethodDef};
use crate::pass::{Pass, PassScope};

pub struct DomTreePass;

impl Pass for DomTreePass {
    fn name(&self) -> &str {
        "dom-tree"
    }

    fn scope(&self) -> PassScope {
        PassScope::Method
    }

    fn run_method(&self, method: &mut MethodDef) -> Result<()> {
        if method.blocks.is_empty() {
            return Ok(());
        }

        let entry = method.entry.map(|b| b.0 as usize).unwrap_or(0);
        if entry >= method.blocks.len() {
            return Ok(());
        }

        for block in &mut method.blocks {
            block.dom.idom = None;
            block.dom.children.clear();
            block.dom.frontier.clear();
        }

        let n = method.blocks.len();
        let (rpo, rpo_pos) = compute_rpo(&method.blocks, entry);

        let mut idoms: Vec<Option<usize>> = vec![None; n];
        idoms[entry] = Some(entry);

        let mut changed = true;
        while changed {
            changed = false;
            for &b in rpo.iter().skip(1) {
                let mut new_idom = None;
                for &pred in &method.blocks[b].preds {
                    let p = pred.0 as usize;
                    if idoms[p].is_some() {
                        new_idom = Some(match new_idom {
                            None => p,
                            Some(cur) => intersect(p, cur, &idoms, &rpo_pos),
                        });
                    }
                }
                if new_idom.is_some() && idoms[b] != new_idom {
                    idoms[b] = new_idom;
                    changed = true;
                }
            }
        }

        for (b, &idom_opt) in idoms.iter().enumerate() {
            if b == entry {
                continue;
            }
            if let Some(parent) = idom_opt {
                method.blocks[b].dom.idom = Some(BlockId(parent as u32));
                method.blocks[parent].dom.children.push(BlockId(b as u32));
            }
        }

        compute_frontiers(&mut method.blocks, &idoms, &rpo_pos);
        Ok(())
    }
}

fn compute_rpo(blocks: &[BasicBlock], entry: usize) -> (Vec<usize>, Vec<usize>) {
    let n = blocks.len();
    let mut visited = vec![false; n];
    let mut postorder = Vec::with_capacity(n);
    let mut stack: Vec<(usize, usize)> = vec![(entry, 0)];
    visited[entry] = true;

    while let Some((node, edge_idx)) = stack.last_mut() {
        let succs = &blocks[*node].succs;
        if *edge_idx < succs.len() {
            let next = succs[*edge_idx].0 as usize;
            *edge_idx += 1;
            if next < n && !visited[next] {
                visited[next] = true;
                stack.push((next, 0));
            }
        } else {
            postorder.push(*node);
            stack.pop();
        }
    }

    postorder.reverse();
    let mut rpo_pos = vec![usize::MAX; n];
    for (pos, &b) in postorder.iter().enumerate() {
        rpo_pos[b] = pos;
    }
    (postorder, rpo_pos)
}

fn intersect(mut b1: usize, mut b2: usize, idoms: &[Option<usize>], rpo_pos: &[usize]) -> usize {
    while b1 != b2 {
        while rpo_pos[b1] > rpo_pos[b2] {
            match idoms[b1] {
                Some(p) if p != b1 => b1 = p,
                _ => return b1,
            }
        }
        while rpo_pos[b2] > rpo_pos[b1] {
            match idoms[b2] {
                Some(p) if p != b2 => b2 = p,
                _ => return b2,
            }
        }
    }
    b1
}

fn compute_frontiers(blocks: &mut [BasicBlock], idoms: &[Option<usize>], rpo_pos: &[usize]) {
    let n = blocks.len();
    let mut frontier_stamp = vec![usize::MAX; n];
    for b in 0..n {
        if rpo_pos[b] == usize::MAX || blocks[b].preds.len() < 2 {
            continue;
        }
        let reachable_count = blocks[b]
            .preds
            .iter()
            .filter(|p| rpo_pos[p.0 as usize] != usize::MAX)
            .count();

        if reachable_count < 2 {
            continue;
        }

        let b_idom = idoms[b];
        let b_id = BlockId(b as u32);
        let pred_count = blocks[b].preds.len();
        for pi in 0..pred_count {
            let p = blocks[b].preds[pi].0 as usize;
            if rpo_pos[p] == usize::MAX {
                continue;
            }
            let mut runner = p;
            while Some(runner) != b_idom {
                if frontier_stamp[runner] != b {
                    frontier_stamp[runner] = b;
                    blocks[runner].dom.frontier.push(b_id);
                }
                match idoms[runner] {
                    Some(next) if next != runner => runner = next,
                    _ => break,
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{Cond, Instruction, MethodId, Modifiers, Op, OpPayload, Operand};
    use crate::pass::block_splitter::BlockSplitterPass;

    fn make_method(insns: Vec<Instruction>) -> MethodDef {
        let mut m = MethodDef::new(MethodId(0), "test".into(), Modifiers::PUBLIC);
        let mut b = BasicBlock::new(BlockId(0), 0);
        b.insns = insns;
        m.blocks.push(b);
        BlockSplitterPass.run_method(&mut m).unwrap();
        DomTreePass.run_method(&mut m).unwrap();
        m
    }

    #[test]
    fn diamond_dominators_and_frontier() {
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

        let m = make_method(vec![br, c1, jmp, c2, ret]);
        assert_eq!(m.blocks[0].dom.idom, None);
        assert_eq!(m.blocks[1].dom.idom, Some(BlockId(0)));
        assert_eq!(m.blocks[2].dom.idom, Some(BlockId(0)));
        assert_eq!(m.blocks[3].dom.idom, Some(BlockId(0)));
        assert_eq!(m.blocks[1].dom.frontier, vec![BlockId(3)]);
        assert_eq!(m.blocks[2].dom.frontier, vec![BlockId(3)]);
        assert!(m.blocks[3].dom.frontier.is_empty());
    }

    #[test]
    fn loop_dominators_and_self_frontier() {
        let c0 = Instruction::new(Op::Const, 0);
        let mut br = Instruction::new(Op::Branch, 1);
        br.payload = OpPayload::Cond(Cond::Lt);
        br.operands.push(Operand::Int(0));
        br.operands.push(Operand::Int(1));
        br.operands.push(Operand::Int(1));
        let ret = Instruction::new(Op::Return, 3);

        let m = make_method(vec![c0, br, ret]);
        assert_eq!(m.blocks[1].dom.idom, Some(BlockId(0)));
        assert_eq!(m.blocks[2].dom.idom, Some(BlockId(1)));
        assert_eq!(m.blocks[1].dom.frontier, vec![BlockId(1)]);
    }
}
