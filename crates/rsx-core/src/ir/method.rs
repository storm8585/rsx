use crate::ir::access::AccessFlags;
use crate::ir::block::{BlockId, BlockNode};
use crate::ir::insn::RegisterRef;
use crate::ir::types::ArgType;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct MethodId(pub u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProcessState {
    NotLoaded,
    Loaded,
    ProcessStarted,
    ProcessComplete,
}

#[derive(Debug)]
pub struct MethodNode {
    pub id: MethodId,
    pub name: String,
    pub short_id: String,
    pub access: AccessFlags,
    pub return_type: ArgType,
    pub arg_types: Vec<ArgType>,
    pub type_parameters: Vec<ArgType>,
    pub state: ProcessState,
    pub has_code: bool,
    pub register_count: u16,
    pub blocks: Vec<BlockNode>,
    pub enter_block: Option<BlockId>,
    pub exit_block: Option<BlockId>,
    pub this_arg: Option<RegisterRef>,
    pub args: Vec<RegisterRef>,
}

impl MethodNode {
    pub fn new(id: MethodId, name: String, access: AccessFlags) -> Self {
        Self {
            id,
            name,
            short_id: String::new(),
            access,
            return_type: ArgType::VOID,
            arg_types: Vec::new(),
            type_parameters: Vec::new(),
            state: ProcessState::NotLoaded,
            has_code: false,
            register_count: 0,
            blocks: Vec::new(),
            enter_block: None,
            exit_block: None,
            this_arg: None,
            args: Vec::new(),
        }
    }

    pub fn is_constructor(&self) -> bool {
        self.name == "<init>"
    }

    pub fn is_class_init(&self) -> bool {
        self.name == "<clinit>"
    }

    pub fn block_count(&self) -> usize {
        self.blocks.len()
    }

    pub fn get_block(&self, id: BlockId) -> Option<&BlockNode> {
        self.blocks.iter().find(|b| b.id == id)
    }

    pub fn get_block_mut(&mut self, id: BlockId) -> Option<&mut BlockNode> {
        self.blocks.iter_mut().find(|b| b.id == id)
    }
}
