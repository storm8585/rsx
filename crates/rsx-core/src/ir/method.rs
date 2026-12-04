use crate::ir::access::Modifiers;
use crate::ir::block::{BasicBlock, BlockId};
use crate::ir::insn::Reg;
use crate::ir::types::ValueType;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct MethodId(pub u32);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AnalysisState {
    Raw,
    Parsed,
    Analyzed,
    Failed(String),
}

#[derive(Debug)]
pub struct MethodDef {
    pub id: MethodId,
    pub name: String,
    pub signature: String,
    pub modifiers: Modifiers,
    pub return_type: ValueType,
    pub param_types: Vec<ValueType>,
    pub type_params: Vec<ValueType>,
    pub state: AnalysisState,
    pub reg_count: u16,
    pub blocks: Vec<BasicBlock>,
    pub entry: Option<BlockId>,
    pub exit: Option<BlockId>,
    pub receiver: Option<Reg>,
    pub params: Vec<Reg>,
}

impl MethodDef {
    pub fn new(id: MethodId, name: String, modifiers: Modifiers) -> Self {
        Self {
            id,
            name,
            signature: String::new(),
            modifiers,
            return_type: ValueType::VOID,
            param_types: Vec::new(),
            type_params: Vec::new(),
            state: AnalysisState::Raw,
            reg_count: 0,
            blocks: Vec::new(),
            entry: None,
            exit: None,
            receiver: None,
            params: Vec::new(),
        }
    }

    pub fn is_constructor(&self) -> bool {
        self.name == "<init>"
    }

    pub fn is_static_init(&self) -> bool {
        self.name == "<clinit>"
    }

    pub fn block(&self, id: BlockId) -> Option<&BasicBlock> {
        self.blocks.get(id.0 as usize)
    }

    pub fn block_mut(&mut self, id: BlockId) -> Option<&mut BasicBlock> {
        self.blocks.get_mut(id.0 as usize)
    }
}
