use crate::ir::access::Modifiers;
use crate::ir::block::{BasicBlock, BlockId};
use crate::ir::insn::Reg;
use crate::ir::region::Region;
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatchHandler {
    pub catch_type: Option<String>,
    pub handler_offset: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TryRange {
    pub start_offset: u32,
    pub end_offset: u32,
    pub handlers: Vec<CatchHandler>,
}

#[derive(Debug)]
pub struct MethodDef {
    pub id: MethodId,
    pub name: String,
    pub signature: String,
    pub modifiers: Modifiers,
    pub return_type: ValueType,
    pub param_types: Vec<ValueType>,
    pub param_names: Vec<Option<String>>,
    pub type_params: Vec<ValueType>,
    pub state: AnalysisState,
    pub reg_count: u16,
    pub in_regs: u16,
    pub blocks: Vec<BasicBlock>,
    pub tries: Vec<TryRange>,
    pub entry: Option<BlockId>,
    pub exit: Option<BlockId>,
    pub receiver: Option<Reg>,
    pub params: Vec<Reg>,
    pub region: Option<Region>,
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
            param_names: Vec::new(),
            type_params: Vec::new(),
            state: AnalysisState::Raw,
            reg_count: 0,
            in_regs: 0,
            blocks: Vec::new(),
            tries: Vec::new(),
            entry: None,
            exit: None,
            receiver: None,
            params: Vec::new(),
            region: None,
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

    pub fn param_reg_map(&self) -> Vec<(u16, Option<usize>)> {
        let mut map = Vec::new();
        if self.in_regs == 0 || self.reg_count < self.in_regs {
            return map;
        }
        let mut cur = self.reg_count - self.in_regs;
        if !self.modifiers.is_static() {
            map.push((cur, None));
            cur += 1;
        }
        for (idx, ty) in self.param_types.iter().enumerate() {
            if cur >= self.reg_count {
                break;
            }
            map.push((cur, Some(idx)));
            cur += ty.reg_width() as u16;
        }
        map
    }
}
