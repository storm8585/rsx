use crate::ir::block::BlockId;
use crate::ir::insn::{Cond, Operand};

#[derive(Debug, Clone, PartialEq)]
pub enum Region {
    Seq(Vec<Region>),
    Block(BlockId),
    If {
        cond_block: BlockId,
        cond: Cond,
        lhs: Operand,
        rhs: Operand,
        then_region: Box<Region>,
        else_region: Option<Box<Region>>,
    },
    Loop {
        header: BlockId,
        cond: Option<(Cond, Operand, Operand)>,
        body: Box<Region>,
    },
    DoWhile {
        cond: (Cond, Operand, Operand),
        body: Box<Region>,
    },
    Break,
    Continue,
    Switch {
        cond_block: BlockId,
        value: Operand,
        cases: Vec<(Vec<i32>, Region)>,
        default: Option<Box<Region>>,
    },
    TryCatch {
        body: Box<Region>,
        catches: Vec<(Option<String>, Region)>,
    },
}
