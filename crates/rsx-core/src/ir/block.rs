use crate::ir::insn::Instruction;
use smallvec::SmallVec;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct BlockId(pub u32);

#[derive(Debug, Clone, Default)]
pub struct DomInfo {
    pub idom: Option<BlockId>,
    pub children: Vec<BlockId>,
    pub frontier: Vec<BlockId>,
}

#[derive(Debug, Clone)]
pub struct BasicBlock {
    pub id: BlockId,
    pub start_offset: u32,
    pub insns: Vec<Instruction>,
    pub preds: SmallVec<[BlockId; 4]>,
    pub succs: SmallVec<[BlockId; 2]>,
    pub dom: DomInfo,
}

impl BasicBlock {
    pub fn new(id: BlockId, start_offset: u32) -> Self {
        Self {
            id,
            start_offset,
            insns: Vec::new(),
            preds: SmallVec::new(),
            succs: SmallVec::new(),
            dom: DomInfo::default(),
        }
    }
}
