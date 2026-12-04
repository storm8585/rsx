use crate::ir::insn::InsnNode;
use smallvec::SmallVec;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct BlockId(pub u32);

#[derive(Debug, Clone, Default)]
pub struct DominatorInfo {
    pub idom: Option<BlockId>,
    pub dominates: Vec<BlockId>,
    pub frontier: Vec<BlockId>,
}

#[derive(Debug, Clone)]
pub struct BlockNode {
    pub id: BlockId,
    pub position: u32,
    pub start_offset: u32,
    pub instructions: Vec<InsnNode>,
    pub predecessors: SmallVec<[BlockId; 4]>,
    pub successors: SmallVec<[BlockId; 2]>,
    pub dominator_info: DominatorInfo,
}

impl BlockNode {
    pub fn new(id: BlockId, offset: u32) -> Self {
        Self {
            id,
            position: id.0,
            start_offset: offset,
            instructions: Vec::new(),
            predecessors: SmallVec::new(),
            successors: SmallVec::new(),
            dominator_info: DominatorInfo::default(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.instructions.is_empty()
    }

    pub fn insn_count(&self) -> usize {
        self.instructions.len()
    }
}
