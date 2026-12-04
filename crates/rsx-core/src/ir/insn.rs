use crate::ir::types::ArgType;
use smallvec::SmallVec;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum InsnType {
    Const,
    ConstStr,
    ConstClass,
    Arith,
    Neg,
    Not,
    Move,
    MoveMulti,
    Cast,
    Return,
    Goto,
    If,
    Switch,
    SwitchData,
    Throw,
    MoveException,
    CmpL,
    CmpG,
    MonitorEnter,
    MonitorExit,
    CheckCast,
    InstanceOf,
    ArrayLength,
    FillArray,
    FillArrayData,
    FilledNewArray,
    Aget,
    Aput,
    NewArray,
    NewInstance,
    Iget,
    Iput,
    Sget,
    Sput,
    Invoke,
    MoveResult,
    Nop,
    Ternary,
    Constructor,
    Break,
    Continue,
    StrConcat,
    OneArg,
    Phi,
    RegionArg,
    JavaJsr,
    JavaRet,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ArithOp {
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
pub enum CompareOp {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct RegisterRef {
    pub reg_num: u16,
    pub ssa_version: Option<u32>,
    pub arg_type: ArgType,
}

#[derive(Debug, Clone, PartialEq)]
pub enum InsnArg {
    Register(RegisterRef),
    Literal(i64),
    LiteralStr(String),
    TypeRef(ArgType),
    Wrapped(Box<InsnNode>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct InsnNode {
    pub insn_type: InsnType,
    pub result: Option<RegisterRef>,
    pub args: SmallVec<[InsnArg; 3]>,
    pub offset: u32,
    pub extra: InsnExtra,
    pub source_line: Option<u32>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub enum InsnExtra {
    #[default]
    None,
    Arith(ArithOp),
    Compare(CompareOp),
    Invoke {
        method_ref: String,
        invoke_type: InvokeType,
    },
    Field {
        field_ref: String,
    },
    Switch {
        keys: Vec<i32>,
        targets: Vec<u32>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InvokeType {
    Virtual,
    Super,
    Direct,
    Static,
    Interface,
    CustomDynamic,
}

impl InsnNode {
    pub fn new(insn_type: InsnType, offset: u32) -> Self {
        Self {
            insn_type,
            result: None,
            args: SmallVec::new(),
            offset,
            extra: InsnExtra::None,
            source_line: None,
        }
    }

    pub fn args_count(&self) -> usize {
        self.args.len()
    }

    pub fn has_result(&self) -> bool {
        self.result.is_some()
    }
}
