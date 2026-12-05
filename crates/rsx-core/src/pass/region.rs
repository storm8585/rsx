use crate::error::Result;
use crate::ir::{BasicBlock, BlockId, Cond, MethodDef, Op, OpPayload, Operand, Region, TryRange};
use crate::pass::{Pass, PassScope};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

pub struct RegionPass;

impl Pass for RegionPass {
    fn name(&self) -> &str {
        "region"
    }

    fn scope(&self) -> PassScope {
        PassScope::Method
    }

    fn run_method(&self, method: &mut MethodDef) -> Result<()> {
        if method.blocks.is_empty() {
            return Ok(());
        }
        let entry = method.entry.unwrap_or(BlockId(0));
        if (entry.0 as usize) >= method.blocks.len() {
            return Ok(());
        }

        let mut offset_to_block = HashMap::with_capacity(method.blocks.len());
        let mut handler_blocks = HashSet::new();
        for blk in &method.blocks {
            offset_to_block.insert(blk.start_offset, blk.id);
        }
        for tr in &method.tries {
            for h in &tr.handlers {
                if let Some(&id) = offset_to_block.get(&h.handler_offset) {
                    handler_blocks.insert(id);
                }
            }
        }

        let mut ctx = RegionCtx {
            blocks: &method.blocks,
            tries: &method.tries,
            offset_to_block: &offset_to_block,
            handler_blocks: &handler_blocks,
            visited: HashSet::new(),
            active: HashSet::new(),
            wrapped_tries: HashSet::new(),
        };

        let region = ctx.build_seq(entry, None);
        method.region = Some(region);
        Ok(())
    }
}

struct RegionCtx<'a> {
    blocks: &'a [BasicBlock],
    tries: &'a [TryRange],
    offset_to_block: &'a HashMap<u32, BlockId>,
    handler_blocks: &'a HashSet<BlockId>,
    visited: HashSet<BlockId>,
    active: HashSet<BlockId>,
    wrapped_tries: HashSet<usize>,
}

impl<'a> RegionCtx<'a> {
    fn normal_succs(&self, bid: BlockId) -> Vec<BlockId> {
        let Some(blk) = self.blocks.get(bid.0 as usize) else {
            return Vec::new();
        };
        blk.succs
            .iter()
            .copied()
            .filter(|s| !self.handler_blocks.contains(s))
            .collect()
    }

    fn build_seq(&mut self, start: BlockId, stop: Option<BlockId>) -> Region {
        let mut items = Vec::new();
        let mut cur = Some(start);

        while let Some(bid) = cur {
            if Some(bid) == stop || self.visited.contains(&bid) || self.active.contains(&bid) {
                break;
            }
            let Some(block) = self.blocks.get(bid.0 as usize) else {
                break;
            };

            if let Some((try_idx, tr)) = self.find_try_start(block.start_offset) {
                self.wrapped_tries.insert(try_idx);
                let after_try = self
                    .blocks
                    .iter()
                    .find(|b| {
                        b.start_offset >= tr.end_offset && !self.handler_blocks.contains(&b.id)
                    })
                    .map(|b| b.id);
                let try_stop = after_try.or(stop);
                let body = self.build_seq(bid, try_stop);

                let mut catches = Vec::new();
                for h in &tr.handlers {
                    if let Some(&hid) = self.offset_to_block.get(&h.handler_offset) {
                        let catch_reg = self.build_seq(hid, try_stop);
                        catches.push((h.catch_type.clone(), catch_reg));
                    }
                }
                items.push(Region::TryCatch {
                    body: Box::new(body),
                    catches,
                });
                cur = after_try;
                continue;
            }

            let succs = self.normal_succs(bid);
            let is_loop_header = block
                .preds
                .iter()
                .any(|p| p.0 >= bid.0 && self.blocks[p.0 as usize].succs.contains(&bid));

            self.visited.insert(bid);
            self.active.insert(bid);

            if is_loop_header && succs.len() == 2 {
                let body_start = succs[0];
                let exit = succs[1];
                let loop_cond = block.insns.last().and_then(|last| {
                    if last.op == Op::Branch
                        && let OpPayload::Cond(c) = last.payload
                    {
                        let lhs = last.operands.first().cloned().unwrap_or(Operand::Int(0));
                        let rhs = last.operands.get(1).cloned().unwrap_or(Operand::Int(0));
                        Some((c, lhs, rhs))
                    } else {
                        None
                    }
                });
                let body = if body_start == bid {
                    Region::Block(bid)
                } else {
                    let inner = self.build_seq(body_start, Some(bid));
                    if block.insns.len() <= 1 && loop_cond.is_some() {
                        inner
                    } else {
                        Region::Seq(vec![Region::Block(bid), inner])
                    }
                };
                items.push(Region::Loop {
                    header: bid,
                    cond: loop_cond,
                    body: Box::new(body),
                });
                self.active.remove(&bid);
                cur = Some(exit);
                continue;
            }

            if let Some(last) = block.insns.last()
                && last.op == Op::Switch
                && let OpPayload::Switch { keys, targets } = &last.payload
            {
                let value = last.operands.first().cloned().unwrap_or(Operand::Int(0));
                let default_id = succs.last().copied();
                let mut grouped: BTreeMap<BlockId, Vec<i32>> = BTreeMap::new();
                for (&k, &t_off) in keys.iter().zip(targets.iter()) {
                    if let Some(&tid) = self.offset_to_block.get(&t_off) {
                        grouped.entry(tid).or_default().push(k);
                    }
                }

                let merge = stop;
                let mut cases = Vec::new();
                for (tid, case_keys) in grouped {
                    if Some(tid) == default_id {
                        continue;
                    }
                    let reg = self.build_seq(tid, merge);
                    cases.push((case_keys, reg));
                }
                let default_reg = default_id
                    .filter(|&d| Some(d) != merge)
                    .map(|d| Box::new(self.build_seq(d, merge)));

                items.push(Region::Switch {
                    cond_block: bid,
                    value,
                    cases,
                    default: default_reg,
                });
                self.active.remove(&bid);
                cur = merge;
                continue;
            }

            if let Some(last) = block.insns.last()
                && last.op == Op::Branch
                && succs.len() == 2
                && let OpPayload::Cond(cond) = last.payload
            {
                let then_id = succs[0];
                let else_id = succs[1];
                let merge = find_merge(self.blocks, then_id, else_id, stop, self.handler_blocks);

                let lhs = last.operands.first().cloned().unwrap_or(Operand::Int(0));
                let rhs = last.operands.get(1).cloned().unwrap_or(Operand::Int(0));

                let (eff_cond, then_reg, else_reg) = if Some(then_id) == merge {
                    let fallthrough = self.build_seq(else_id, merge);
                    (invert_cond(cond), fallthrough, None)
                } else if Some(else_id) == merge {
                    let branch_body = self.build_seq(then_id, merge);
                    (cond, branch_body, None)
                } else {
                    let branch_body = self.build_seq(then_id, merge);
                    let fallthrough = self.build_seq(else_id, merge);
                    (cond, branch_body, Some(Box::new(fallthrough)))
                };

                items.push(Region::If {
                    cond_block: bid,
                    cond: eff_cond,
                    lhs,
                    rhs,
                    then_region: Box::new(then_reg),
                    else_region: else_reg,
                });
                self.active.remove(&bid);
                cur = merge;
                continue;
            }

            items.push(Region::Block(bid));
            self.active.remove(&bid);
            cur = succs.first().copied();
        }

        match items.len() {
            1 => items.into_iter().next().unwrap(),
            _ => Region::Seq(items),
        }
    }

    fn find_try_start(&self, offset: u32) -> Option<(usize, &'a TryRange)> {
        self.tries
            .iter()
            .enumerate()
            .find(|(idx, tr)| !self.wrapped_tries.contains(idx) && tr.start_offset == offset)
    }
}

fn invert_cond(c: Cond) -> Cond {
    match c {
        Cond::Eq => Cond::Ne,
        Cond::Ne => Cond::Eq,
        Cond::Lt => Cond::Ge,
        Cond::Ge => Cond::Lt,
        Cond::Gt => Cond::Le,
        Cond::Le => Cond::Gt,
    }
}

fn find_merge(
    blocks: &[BasicBlock],
    a: BlockId,
    b: BlockId,
    stop: Option<BlockId>,
    handler_blocks: &HashSet<BlockId>,
) -> Option<BlockId> {
    if a == b {
        return Some(a);
    }
    let reach_a = reachable_set(blocks, a, stop, handler_blocks);
    let mut queue = VecDeque::new();
    let mut seen = HashSet::new();
    queue.push_back(b);
    seen.insert(b);

    while let Some(cur) = queue.pop_front() {
        if reach_a.contains(&cur) {
            return Some(cur);
        }
        if Some(cur) == stop {
            continue;
        }
        if let Some(blk) = blocks.get(cur.0 as usize) {
            for &s in &blk.succs {
                if !handler_blocks.contains(&s) && seen.insert(s) {
                    queue.push_back(s);
                }
            }
        }
    }
    stop
}

fn reachable_set(
    blocks: &[BasicBlock],
    start: BlockId,
    stop: Option<BlockId>,
    handler_blocks: &HashSet<BlockId>,
) -> HashSet<BlockId> {
    let mut set = HashSet::new();
    let mut queue = VecDeque::new();
    set.insert(start);
    queue.push_back(start);

    while let Some(cur) = queue.pop_front() {
        if Some(cur) == stop {
            continue;
        }
        if let Some(blk) = blocks.get(cur.0 as usize) {
            for &s in &blk.succs {
                if !handler_blocks.contains(&s) && set.insert(s) {
                    queue.push_back(s);
                }
            }
        }
    }
    set
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{CatchHandler, Instruction, MethodId, Modifiers};
    use crate::pass::block_splitter::BlockSplitterPass;

    fn structure(insns: Vec<Instruction>, tries: Vec<TryRange>) -> MethodDef {
        let mut m = MethodDef::new(MethodId(0), "test".into(), Modifiers::PUBLIC);
        m.tries = tries;
        let mut b = BasicBlock::new(BlockId(0), 0);
        b.insns = insns;
        m.blocks.push(b);
        BlockSplitterPass.run_method(&mut m).unwrap();
        RegionPass.run_method(&mut m).unwrap();
        m
    }

    #[test]
    fn structures_if_else_region() {
        let mut br = Instruction::new(Op::Branch, 0);
        br.payload = OpPayload::Cond(Cond::Eq);
        br.operands.push(Operand::Int(1));
        br.operands.push(Operand::Int(0));
        br.operands.push(Operand::Int(4));

        let c1 = Instruction::new(Op::Const, 2);
        let mut jmp = Instruction::new(Op::Jump, 3);
        jmp.operands.push(Operand::Int(5));

        let c2 = Instruction::new(Op::Const, 4);
        let ret = Instruction::new(Op::Return, 5);

        let m = structure(vec![br, c1, jmp, c2, ret], Vec::new());
        let Region::Seq(items) = m.region.unwrap() else {
            panic!("expected Seq");
        };
        assert!(matches!(
            &items[0],
            Region::If {
                else_region: Some(_),
                ..
            }
        ));
    }

    #[test]
    fn structures_try_catch_region() {
        let c1 = Instruction::new(Op::Const, 0);
        let ret1 = Instruction::new(Op::Return, 1);
        let catch_ex = Instruction::new(Op::CatchException, 2);
        let ret2 = Instruction::new(Op::Return, 3);

        let tries = vec![TryRange {
            start_offset: 0,
            end_offset: 2,
            handlers: vec![CatchHandler {
                catch_type: Some("java.lang.Exception".into()),
                handler_offset: 2,
            }],
        }];

        let m = structure(vec![c1, ret1, catch_ex, ret2], tries);
        assert!(matches!(
            m.region.unwrap(),
            Region::TryCatch { catches, .. } if catches.len() == 1
        ));
    }
}
