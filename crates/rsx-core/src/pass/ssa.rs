use crate::error::Result;
use crate::ir::{BasicBlock, BlockId, Instruction, MethodDef, Op, Operand, Reg, ValueType};
use crate::pass::{Pass, PassScope};
use std::collections::{BTreeMap, BTreeSet, HashMap};

pub struct SsaPass;

impl Pass for SsaPass {
    fn name(&self) -> &str {
        "ssa"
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

        let defs = collect_defs(&method.blocks);
        if !defs.is_empty() {
            insert_phis(&mut method.blocks, &defs);
        }

        let mut next_ver: HashMap<u16, u32> = HashMap::new();
        let mut stacks: HashMap<u16, Vec<u32>> = HashMap::new();
        rename_block(entry, &mut method.blocks, &mut stacks, &mut next_ver);

        Ok(())
    }
}

fn collect_defs(blocks: &[BasicBlock]) -> BTreeMap<u16, BTreeSet<usize>> {
    let mut defs: BTreeMap<u16, BTreeSet<usize>> = BTreeMap::new();
    for (b_idx, block) in blocks.iter().enumerate() {
        for insn in &block.insns {
            if let Some(dst) = &insn.dst {
                defs.entry(dst.index).or_default().insert(b_idx);
            }
        }
    }
    defs
}

fn insert_phis(blocks: &mut [BasicBlock], defs: &BTreeMap<u16, BTreeSet<usize>>) {
    let n = blocks.len();
    let mut pending_phis: Vec<Vec<Instruction>> = vec![Vec::new(); n];
    let mut in_worklist = vec![0u32; n];
    let mut has_phi = vec![0u32; n];
    let mut worklist: Vec<usize> = Vec::new();
    let mut stamp = 0u32;

    for (&reg_idx, def_blocks) in defs {
        stamp = stamp.wrapping_add(1);
        if stamp == 0 {
            in_worklist.fill(0);
            has_phi.fill(0);
            stamp = 1;
        }

        worklist.clear();
        for &b in def_blocks {
            in_worklist[b] = stamp;
            worklist.push(b);
        }

        while let Some(b) = worklist.pop() {
            for &df_id in &blocks[b].dom.frontier {
                let df = df_id.0 as usize;
                if has_phi[df] != stamp {
                    has_phi[df] = stamp;
                    let pred_count = blocks[df].preds.len();
                    let mut phi = Instruction::new(Op::Phi, blocks[df].start_offset);
                    phi.dst = Some(Reg {
                        index: reg_idx,
                        version: None,
                        ty: ValueType::VOID,
                    });
                    for _ in 0..pred_count {
                        phi.operands.push(Operand::Reg(Reg {
                            index: reg_idx,
                            version: None,
                            ty: ValueType::VOID,
                        }));
                    }
                    pending_phis[df].push(phi);

                    if in_worklist[df] != stamp {
                        in_worklist[df] = stamp;
                        worklist.push(df);
                    }
                }
            }
        }
    }

    for (b_idx, mut phis) in pending_phis.into_iter().enumerate() {
        if phis.is_empty() {
            continue;
        }
        phis.append(&mut blocks[b_idx].insns);
        blocks[b_idx].insns = phis;
    }
}

fn current_ver(stacks: &HashMap<u16, Vec<u32>>, reg: u16) -> u32 {
    stacks
        .get(&reg)
        .and_then(|s| s.last().copied())
        .unwrap_or(0)
}

fn rename_operand(op: &mut Operand, stacks: &HashMap<u16, Vec<u32>>) {
    match op {
        Operand::Reg(r) => {
            r.version = Some(current_ver(stacks, r.index));
        }
        Operand::Expr(inner) => {
            for arg in &mut inner.operands {
                rename_operand(arg, stacks);
            }
        }
        _ => {}
    }
}

fn rename_block(
    b: usize,
    blocks: &mut [BasicBlock],
    stacks: &mut HashMap<u16, Vec<u32>>,
    next_ver: &mut HashMap<u16, u32>,
) {
    let mut pushed: Vec<u16> = Vec::new();

    for insn in &mut blocks[b].insns {
        if insn.op != Op::Phi {
            for op in &mut insn.operands {
                rename_operand(op, stacks);
            }
        }
        if let Some(dst) = &mut insn.dst {
            let v = next_ver.entry(dst.index).or_insert(0);
            *v += 1;
            let ver = *v;
            dst.version = Some(ver);
            stacks.entry(dst.index).or_default().push(ver);
            pushed.push(dst.index);
        }
    }

    let b_id = BlockId(b as u32);
    let succs = blocks[b].succs.clone();
    for succ_id in succs {
        let s = succ_id.0 as usize;
        let Some(pred_pos) = blocks[s].preds.iter().position(|&p| p == b_id) else {
            continue;
        };
        for insn in &mut blocks[s].insns {
            if insn.op != Op::Phi {
                break;
            }
            if let Some(dst) = &insn.dst {
                let ver = current_ver(stacks, dst.index);
                if let Some(Operand::Reg(r)) = insn.operands.get_mut(pred_pos) {
                    r.version = Some(ver);
                }
            }
        }
    }

    let children = blocks[b].dom.children.clone();
    for child_id in children {
        rename_block(child_id.0 as usize, blocks, stacks, next_ver);
    }

    for reg_idx in pushed {
        if let Some(stack) = stacks.get_mut(&reg_idx) {
            stack.pop();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{Cond, MethodId, Modifiers, OpPayload};
    use crate::pass::block_splitter::BlockSplitterPass;
    use crate::pass::dom_tree::DomTreePass;

    fn run_ssa(insns: Vec<Instruction>) -> MethodDef {
        let mut m = MethodDef::new(MethodId(0), "test".into(), Modifiers::PUBLIC);
        let mut b = BasicBlock::new(BlockId(0), 0);
        b.insns = insns;
        m.blocks.push(b);
        BlockSplitterPass.run_method(&mut m).unwrap();
        DomTreePass.run_method(&mut m).unwrap();
        SsaPass.run_method(&mut m).unwrap();
        m
    }

    fn reg(index: u16) -> Reg {
        Reg {
            index,
            version: None,
            ty: ValueType::INT,
        }
    }

    #[test]
    fn diamond_inserts_phi_and_renames_versions() {
        let mut br = Instruction::new(Op::Branch, 0);
        br.payload = OpPayload::Cond(Cond::Eq);
        br.operands.push(Operand::Reg(reg(0)));
        br.operands.push(Operand::Int(0));
        br.operands.push(Operand::Int(4));

        let mut c1 = Instruction::new(Op::Const, 2);
        c1.dst = Some(reg(1));
        c1.operands.push(Operand::Int(10));

        let mut jmp = Instruction::new(Op::Jump, 3);
        jmp.operands.push(Operand::Int(5));

        let mut c2 = Instruction::new(Op::Const, 4);
        c2.dst = Some(reg(1));
        c2.operands.push(Operand::Int(20));

        let mut ret = Instruction::new(Op::Return, 5);
        ret.operands.push(Operand::Reg(reg(1)));

        let m = run_ssa(vec![br, c1, jmp, c2, ret]);
        assert_eq!(m.blocks[1].insns[0].dst.as_ref().unwrap().version, Some(1));
        assert_eq!(m.blocks[2].insns[0].dst.as_ref().unwrap().version, Some(2));

        let phi = &m.blocks[3].insns[0];
        assert_eq!(phi.op, Op::Phi);
        assert_eq!(phi.dst.as_ref().unwrap().version, Some(3));
        assert_eq!(phi.operands.len(), 2);

        let ret_insn = &m.blocks[3].insns[1];
        assert_eq!(
            ret_insn.operands[0],
            Operand::Reg(Reg {
                index: 1,
                version: Some(3),
                ty: ValueType::INT,
            })
        );
    }

    #[test]
    fn loop_inserts_phi_with_entry_and_backedge_versions() {
        let mut c0 = Instruction::new(Op::Const, 0);
        c0.dst = Some(reg(0));
        c0.operands.push(Operand::Int(0));

        let mut inc = Instruction::new(Op::Binary, 1);
        inc.dst = Some(reg(0));
        inc.operands.push(Operand::Reg(reg(0)));
        inc.operands.push(Operand::Int(1));

        let mut br = Instruction::new(Op::Branch, 2);
        br.payload = OpPayload::Cond(Cond::Lt);
        br.operands.push(Operand::Reg(reg(0)));
        br.operands.push(Operand::Int(5));
        br.operands.push(Operand::Int(1));

        let mut ret = Instruction::new(Op::Return, 4);
        ret.operands.push(Operand::Reg(reg(0)));

        let m = run_ssa(vec![c0, inc, br, ret]);
        assert_eq!(m.blocks[0].insns[0].dst.as_ref().unwrap().version, Some(1));
        let phi = &m.blocks[1].insns[0];
        assert_eq!(phi.op, Op::Phi);
        assert_eq!(phi.dst.as_ref().unwrap().version, Some(2));
        assert_eq!(phi.operands.len(), 2);
    }
}
