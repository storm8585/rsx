use crate::ir::types::ValueType;
use smallvec::SmallVec;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Op {
    Const,
    ConstStr,
    ConstClass,
    Binary,
    Neg,
    Not,
    Copy,
    CopyMulti,
    Cast,
    Return,
    Jump,
    Branch,
    Switch,
    SwitchTable,
    Throw,
    CatchException,
    CmpL,
    CmpG,
    MonitorEnter,
    MonitorExit,
    CheckCast,
    InstanceOf,
    ArrayLen,
    FillArray,
    FillArrayData,
    NewFilledArray,
    ArrayLoad,
    ArrayStore,
    NewArray,
    NewObject,
    FieldLoad,
    FieldStore,
    StaticLoad,
    StaticStore,
    Call,
    CallResult,
    Nop,
    Select,
    Construct,
    Break,
    Continue,
    StrConcat,
    Wrap,
    Phi,
    RegionArg,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BinaryOp {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    Shl,
    Shr,
    UShr,
    And,
    Or,
    Xor,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Cond {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Reg {
    pub index: u16,
    pub version: Option<u32>,
    pub ty: ValueType,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Operand {
    Reg(Reg),
    Int(i64),
    Str(String),
    Type(ValueType),
    Expr(Box<Instruction>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Instruction {
    pub op: Op,
    pub dst: Option<Reg>,
    pub operands: SmallVec<[Operand; 3]>,
    pub offset: u32,
    pub payload: OpPayload,
    pub line: Option<u32>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub enum OpPayload {
    #[default]
    None,
    Binary(BinaryOp),
    Cond(Cond),
    Call {
        target: String,
        kind: CallKind,
        ret_type: ValueType,
    },
    Field {
        target: String,
    },
    Switch {
        keys: Vec<i32>,
        targets: Vec<u32>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallKind {
    Virtual,
    Super,
    Direct,
    Static,
    Interface,
    Dynamic,
}

impl Instruction {
    pub fn new(op: Op, offset: u32) -> Self {
        Self {
            op,
            dst: None,
            operands: SmallVec::new(),
            offset,
            payload: OpPayload::None,
            line: None,
        }
    }
}
