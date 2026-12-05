use crate::error::Result;
use crate::ir::{BasicBlock, BlockId, Cond, MethodDef, Op, OpPayload, Operand, Region, TryRange};
use crate::pass::{Pass, PassScope};
use std::collections::{BTreeMap, HashMap, VecDeque};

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

        let n = method.blocks.len();
        let mut offset_to_block = HashMap::with_capacity(n);
        let mut handler_blocks = vec![false; n];
        for blk in &method.blocks {
            offset_to_block.insert(blk.start_offset, blk.id);
        }
        for tr in &method.tries {
            for h in &tr.handlers {
                if let Some(&id) = offset_to_block.get(&h.handler_offset)
                    && let Some(slot) = handler_blocks.get_mut(id.0 as usize)
                {
                    *slot = true;
                }
            }
        }
        let mut try_starts = HashMap::with_capacity(method.tries.len());
        for (idx, tr) in method.tries.iter().enumerate() {
            try_starts.entry(tr.start_offset).or_insert(idx);
        }

        let mut ctx = RegionCtx {
            blocks: &method.blocks,
            tries: &method.tries,
            try_starts,
            offset_to_block: &offset_to_block,
            handler_blocks,
            visited: vec![false; n],
            active: vec![false; n],
            wrapped_tries: vec![false; method.tries.len()],
            bfs_mark_a: vec![0; n],
            bfs_mark_b: vec![0; n],
            bfs_stamp: 0,
            bfs_queue: VecDeque::new(),
            loop_stack: Vec::new(),
        };

        let region = ctx.build_seq(entry, None);
        method.region = Some(region);
        Ok(())
    }
}

struct RegionCtx<'a> {
    blocks: &'a [BasicBlock],
    tries: &'a [TryRange],
    try_starts: HashMap<u32, usize>,
    offset_to_block: &'a HashMap<u32, BlockId>,
    handler_blocks: Vec<bool>,
    visited: Vec<bool>,
    active: Vec<bool>,
    wrapped_tries: Vec<bool>,
    bfs_mark_a: Vec<u32>,
    bfs_mark_b: Vec<u32>,
    bfs_stamp: u32,
    bfs_queue: VecDeque<BlockId>,
    loop_stack: Vec<(BlockId, Option<BlockId>)>,
}

impl<'a> RegionCtx<'a> {
    fn is_handler(&self, bid: BlockId) -> bool {
        self.handler_blocks
            .get(bid.0 as usize)
            .copied()
            .unwrap_or(false)
    }

    fn normal_succs(&self, bid: BlockId) -> Vec<BlockId> {
        let Some(blk) = self.blocks.get(bid.0 as usize) else {
            return Vec::new();
        };
        blk.succs
            .iter()
            .copied()
            .filter(|s| !self.is_handler(*s))
            .collect()
    }

    fn build_seq(&mut self, start: BlockId, stop: Option<BlockId>) -> Region {
        let mut items = Vec::new();
        let mut cur = Some(start);

        while let Some(bid) = cur {
            let b_idx = bid.0 as usize;
            if Some(bid) == stop
                || b_idx >= self.blocks.len()
                || self.visited[b_idx]
                || self.active[b_idx]
            {
                break;
            }
            let block = &self.blocks[b_idx];

            if let Some((try_idx, tr)) = self.find_try_start(block.start_offset) {
                self.wrapped_tries[try_idx] = true;
                let after_try = self
                    .blocks
                    .iter()
                    .find(|b| b.start_offset >= tr.end_offset && !self.is_handler(b.id))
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

            self.visited[b_idx] = true;
            self.active[b_idx] = true;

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
                let multi_insn_header = block.insns.len() > 1 && loop_cond.is_some();
                let inner = if body_start == bid {
                    None
                } else {
                    self.loop_stack.push((bid, Some(exit)));
                    let r = self.build_seq(body_start, Some(bid));
                    self.loop_stack.pop();
                    Some(r)
                };
                let (final_cond, body) = if multi_insn_header && let Some((c, lhs, rhs)) = loop_cond
                {
                    let break_if = Region::If {
                        cond_block: bid,
                        cond: invert_cond(c),
                        lhs,
                        rhs,
                        then_region: Box::new(Region::Break),
                        else_region: None,
                    };
                    let body = match inner {
                        Some(r) => Region::Seq(vec![break_if, r]),
                        None => break_if,
                    };
                    (None, body)
                } else {
                    let body = match inner {
                        Some(r) => {
                            if block.insns.len() <= 1 && loop_cond.is_some() {
                                r
                            } else {
                                Region::Seq(vec![Region::Block(bid), r])
                            }
                        }
                        None => Region::Block(bid),
                    };
                    (loop_cond, body)
                };
                items.push(Region::Loop {
                    header: bid,
                    cond: final_cond,
                    body: Box::new(body),
                });
                self.active[b_idx] = false;
                cur = Some(exit);
                continue;
            }

            if is_loop_header
                && succs.len() == 1
                && let Some((cond, exit)) = self.find_do_while_tail(bid, block)
            {
                self.loop_stack.push((bid, Some(exit)));
                let body = if succs[0] == bid {
                    Region::Block(bid)
                } else {
                    let inner = self.build_seq(succs[0], Some(exit));
                    Region::Seq(vec![Region::Block(bid), inner])
                };
                self.loop_stack.pop();
                items.push(Region::DoWhile {
                    cond,
                    body: Box::new(body),
                });
                self.active[b_idx] = false;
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
                self.active[b_idx] = false;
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
                let merge = self.find_merge(then_id, else_id, stop);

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
                self.active[b_idx] = false;
                cur = merge;
                continue;
            }

            items.push(Region::Block(bid));
            self.active[b_idx] = false;
            let next_bid = succs.first().copied();
            if let (Some(next), Some(&(lh, le))) = (next_bid, self.loop_stack.last())
                && Some(next) != stop
            {
                if Some(next) == le {
                    items.push(Region::Break);
                    break;
                }
                if next == lh && block.insns.last().is_some_and(|i| i.op == Op::Jump) {
                    items.push(Region::Continue);
                    break;
                }
            }
            cur = next_bid;
        }

        match items.len() {
            1 => items.into_iter().next().unwrap(),
            _ => Region::Seq(items),
        }
    }

    fn find_do_while_tail(
        &self,
        header: BlockId,
        header_blk: &BasicBlock,
    ) -> Option<((Cond, Operand, Operand), BlockId)> {
        for &p in &header_blk.preds {
            if p.0 < header.0 {
                continue;
            }
            let p_blk = self.blocks.get(p.0 as usize)?;
            let p_succs = self.normal_succs(p);
            if p_succs.len() != 2 {
                continue;
            }
            let last = p_blk.insns.last()?;
            if last.op != Op::Branch {
                continue;
            }
            let OpPayload::Cond(c) = last.payload else {
                continue;
            };
            let lhs = last.operands.first().cloned().unwrap_or(Operand::Int(0));
            let rhs = last.operands.get(1).cloned().unwrap_or(Operand::Int(0));
            if p_succs[0] == header {
                return Some(((c, lhs, rhs), p_succs[1]));
            }
            if p_succs[1] == header {
                return Some(((invert_cond(c), lhs, rhs), p_succs[0]));
            }
        }
        None
    }

    fn find_try_start(&self, offset: u32) -> Option<(usize, &'a TryRange)> {
        if let Some(&idx) = self.try_starts.get(&offset)
            && !self.wrapped_tries[idx]
        {
            return Some((idx, &self.tries[idx]));
        }
        self.tries
            .iter()
            .enumerate()
            .find(|(idx, tr)| !self.wrapped_tries[*idx] && tr.start_offset == offset)
    }

    fn find_merge(&mut self, a: BlockId, b: BlockId, stop: Option<BlockId>) -> Option<BlockId> {
        if a == b {
            return Some(a);
        }
        self.bfs_stamp = self.bfs_stamp.wrapping_add(1);
        if self.bfs_stamp == 0 {
            self.bfs_mark_a.fill(0);
            self.bfs_mark_b.fill(0);
            self.bfs_stamp = 1;
        }
        let stamp = self.bfs_stamp;

        self.bfs_queue.clear();
        if let Some(slot) = self.bfs_mark_a.get_mut(a.0 as usize) {
            *slot = stamp;
            self.bfs_queue.push_back(a);
        }
        while let Some(cur) = self.bfs_queue.pop_front() {
            if Some(cur) == stop {
                continue;
            }
            if let Some(blk) = self.blocks.get(cur.0 as usize) {
                for &s in &blk.succs {
                    let si = s.0 as usize;
                    if !self.is_handler(s)
                        && let Some(slot) = self.bfs_mark_a.get_mut(si)
                        && *slot != stamp
                    {
                        *slot = stamp;
                        self.bfs_queue.push_back(s);
                    }
                }
            }
        }

        self.bfs_queue.clear();
        if let Some(slot) = self.bfs_mark_b.get_mut(b.0 as usize) {
            *slot = stamp;
            self.bfs_queue.push_back(b);
        }
        while let Some(cur) = self.bfs_queue.pop_front() {
            let ci = cur.0 as usize;
            if self.bfs_mark_a.get(ci).copied() == Some(stamp) {
                return Some(cur);
            }
            if Some(cur) == stop {
                continue;
            }
            if let Some(blk) = self.blocks.get(ci) {
                for &s in &blk.succs {
                    let si = s.0 as usize;
                    if !self.is_handler(s)
                        && let Some(slot) = self.bfs_mark_b.get_mut(si)
                        && *slot != stamp
                    {
                        *slot = stamp;
                        self.bfs_queue.push_back(s);
                    }
                }
            }
        }
        stop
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
