use crate::codegen::SourceWriter;
use crate::ir::{
    BasicBlock, BinaryOp, CallKind, ClassDef, ClassKind, Cond, Instruction, MemberScope, MethodDef,
    Op, OpPayload, Operand, Reg, Region, ValueType,
};
use std::collections::{BTreeSet, HashMap, HashSet};

struct EmitCtx<'a> {
    class_name: &'a str,
    in_constructor: bool,
    param_names: HashMap<u16, String>,
    declared: HashSet<String>,
}

impl<'a> EmitCtx<'a> {
    fn new(class_name: &'a str, method: &MethodDef) -> Self {
        let mut param_names = HashMap::new();
        for (reg_idx, p_idx) in method.param_reg_map() {
            let name = match p_idx {
                None => "this".to_string(),
                Some(i) => format!("p{i}"),
            };
            param_names.insert(reg_idx, name);
        }
        Self {
            class_name,
            in_constructor: method.is_constructor(),
            param_names,
            declared: HashSet::new(),
        }
    }
}

pub fn emit_class(cls: &ClassDef) -> String {
    let mut w = SourceWriter::new();
    if !cls.package.is_empty() {
        w.writeln(&format!("package {};", cls.package));
        w.blank_line();
    }

    let imports = collect_imports(cls);
    if !imports.is_empty() {
        for imp in imports {
            w.writeln(&format!("import {imp};"));
        }
        w.blank_line();
    }

    emit_class_body(cls, &mut w);
    w.finish()
}

fn emit_class_body(cls: &ClassDef, w: &mut SourceWriter) {
    let mods = cls.modifiers.format_java(MemberScope::Class);
    let kind_kw = match cls.kind {
        ClassKind::Interface => "interface",
        ClassKind::Enum => "enum",
        ClassKind::Annotation => "@interface",
        ClassKind::Class => "class",
    };

    if !mods.is_empty() {
        w.write(&format!("{mods} "));
    }
    w.write(&format!("{kind_kw} {}", cls.short_name));

    if let Some(sup) = &cls.super_class
        && sup != "java.lang.Object"
    {
        w.write(&format!(" extends {sup}"));
    }
    if !cls.interfaces.is_empty() {
        let kw = if cls.kind == ClassKind::Interface {
            " extends "
        } else {
            " implements "
        };
        w.write(&format!("{kw}{}", cls.interfaces.join(", ")));
    }
    w.open_block();

    for field in &cls.fields {
        let fmods = field.modifiers.format_java(MemberScope::Field);
        if !fmods.is_empty() {
            w.write(&format!("{fmods} "));
        }
        w.writeln(&format!("{} {};", field.ty, field.name));
    }

    if !cls.fields.is_empty() && !cls.methods.is_empty() {
        w.blank_line();
    }

    for (i, method) in cls.methods.iter().enumerate() {
        if i > 0 {
            w.blank_line();
        }
        emit_method(&cls.full_name, &cls.short_name, method, w);
    }

    for inner in &cls.nested {
        w.blank_line();
        emit_class_body(inner, w);
    }

    w.close_block();
}

pub fn emit_method(class_name: &str, short_class: &str, method: &MethodDef, w: &mut SourceWriter) {
    if method.is_static_init() {
        w.write("static");
    } else {
        let mmods = method.modifiers.format_java(MemberScope::Method);
        if !mmods.is_empty() {
            w.write(&format!("{mmods} "));
        }
        if !method.is_constructor() {
            w.write(&format!("{} ", method.return_type));
        }

        let params: Vec<String> = method
            .param_types
            .iter()
            .enumerate()
            .map(|(i, ty)| format!("{ty} p{i}"))
            .collect();

        let fn_name = if method.is_constructor() {
            short_class
        } else {
            &method.name
        };
        w.write(&format!("{fn_name}({})", params.join(", ")));
    }

    if method.blocks.is_empty() {
        w.writeln(";");
        return;
    }

    let mut ctx = EmitCtx::new(class_name, method);
    w.open_block();
    if let Some(region) = &method.region {
        emit_region(region, &method.blocks, &mut ctx, w);
    } else {
        for block in &method.blocks {
            emit_block_insns(block, false, &mut ctx, w);
        }
    }
    w.close_block();
}

fn emit_region(
    region: &Region,
    blocks: &[BasicBlock],
    ctx: &mut EmitCtx<'_>,
    w: &mut SourceWriter,
) {
    match region {
        Region::Seq(items) => {
            for item in items {
                emit_region(item, blocks, ctx, w);
            }
        }
        Region::Block(id) => {
            if let Some(blk) = blocks.get(id.0 as usize) {
                emit_block_insns(blk, false, ctx, w);
            }
        }
        Region::If {
            cond_block,
            cond,
            lhs,
            rhs,
            then_region,
            else_region,
        } => {
            if let Some(blk) = blocks.get(cond_block.0 as usize) {
                emit_block_insns(blk, true, ctx, w);
            }
            let mut cond_parts = vec![format!(
                "{} {} {}",
                fmt_operand(lhs, ctx),
                fmt_cond(*cond),
                fmt_operand(rhs, ctx)
            )];
            let mut cur_then = then_region.as_ref();
            while else_region.is_none()
                && let Region::If {
                    cond_block: ib,
                    cond: ic,
                    lhs: il,
                    rhs: ir,
                    then_region: it,
                    else_region: None,
                } = cur_then
                && blocks
                    .get(ib.0 as usize)
                    .is_some_and(|b| b.insns.len() <= 1)
            {
                cond_parts.push(format!(
                    "{} {} {}",
                    fmt_operand(il, ctx),
                    fmt_cond(*ic),
                    fmt_operand(ir, ctx)
                ));
                cur_then = it.as_ref();
            }

            w.write(&format!("if ({})", cond_parts.join(" && ")));
            w.open_block();
            emit_region(cur_then, blocks, ctx, w);
            if let Some(else_reg) = else_region {
                w.dedent();
                w.write("} else");
                w.open_block();
                emit_region(else_reg, blocks, ctx, w);
            }
            w.close_block();
        }
        Region::Loop { cond, body, .. } => {
            match cond {
                Some((c, lhs, rhs)) => {
                    w.write(&format!(
                        "while ({} {} {})",
                        fmt_operand(lhs, ctx),
                        fmt_cond(*c),
                        fmt_operand(rhs, ctx)
                    ));
                }
                None => {
                    w.write("while (true)");
                }
            }
            w.open_block();
            emit_region(body, blocks, ctx, w);
            w.close_block();
        }
        Region::Switch {
            cond_block,
            value,
            cases,
            default,
        } => {
            if let Some(blk) = blocks.get(cond_block.0 as usize) {
                emit_block_insns(blk, true, ctx, w);
            }
            w.write(&format!("switch ({})", fmt_operand(value, ctx)));
            w.open_block();
            for (keys, reg) in cases {
                for k in keys {
                    w.writeln(&format!("case {k}:"));
                }
                w.indent();
                emit_region(reg, blocks, ctx, w);
                w.writeln("break;");
                w.dedent();
            }
            if let Some(def) = default {
                w.writeln("default:");
                w.indent();
                emit_region(def, blocks, ctx, w);
                w.dedent();
            }
            w.close_block();
        }
        Region::TryCatch { body, catches } => {
            w.write("try");
            w.open_block();
            emit_region(body, blocks, ctx, w);
            for (catch_ty, reg) in catches {
                w.dedent();
                let ty_name = catch_ty
                    .as_deref()
                    .map(|t| t.rsplit('.').next().unwrap_or(t))
                    .unwrap_or("Throwable");
                w.write(&format!("}} catch ({ty_name} e)"));
                w.open_block();
                emit_region(reg, blocks, ctx, w);
            }
            w.close_block();
        }
    }
}

fn collect_imports(cls: &ClassDef) -> BTreeSet<String> {
    let mut imports = BTreeSet::new();
    let pkg = &cls.package;

    if let Some(sup) = &cls.super_class {
        maybe_add_import(sup, pkg, &mut imports);
    }
    for iface in &cls.interfaces {
        maybe_add_import(iface, pkg, &mut imports);
    }
    for f in &cls.fields {
        collect_type_imports(&f.ty, pkg, &mut imports);
    }
    for m in &cls.methods {
        collect_type_imports(&m.return_type, pkg, &mut imports);
        for p in &m.param_types {
            collect_type_imports(p, pkg, &mut imports);
        }
        for b in &m.blocks {
            for insn in &b.insns {
                collect_insn_imports(insn, pkg, &mut imports);
            }
        }
    }

    imports
}

fn collect_type_imports(ty: &ValueType, pkg: &str, imports: &mut BTreeSet<String>) {
    match ty {
        ValueType::Object(name) => maybe_add_import(name, pkg, imports),
        ValueType::Array(elem) => collect_type_imports(elem, pkg, imports),
        ValueType::Generic { base, params } => {
            maybe_add_import(base, pkg, imports);
            for p in params {
                collect_type_imports(p, pkg, imports);
            }
        }
        ValueType::TypeVar { upper_bound, .. } => {
            if let Some(u) = upper_bound {
                collect_type_imports(u, pkg, imports);
            }
        }
        ValueType::Wildcard { upper, lower } => {
            if let Some(u) = upper {
                collect_type_imports(u, pkg, imports);
            }
            if let Some(l) = lower {
                collect_type_imports(l, pkg, imports);
            }
        }
        ValueType::Primitive(_) | ValueType::Unresolved(_) => {}
    }
}

fn collect_insn_imports(insn: &Instruction, pkg: &str, imports: &mut BTreeSet<String>) {
    if let Some(r) = &insn.dst {
        collect_type_imports(&r.ty, pkg, imports);
    }
    if let OpPayload::Call { target, .. } = &insn.payload {
        let head = target.split('(').next().unwrap_or(target);
        if let Some((owner, _)) = head.rsplit_once('.') {
            maybe_add_import(owner, pkg, imports);
        }
    }
    for op in &insn.operands {
        match op {
            Operand::Reg(r) => collect_type_imports(&r.ty, pkg, imports),
            Operand::Type(t) => collect_type_imports(t, pkg, imports),
            Operand::Expr(inner) => collect_insn_imports(inner, pkg, imports),
            _ => {}
        }
    }
}

fn maybe_add_import(fqcn: &str, current_pkg: &str, imports: &mut BTreeSet<String>) {
    if !fqcn.contains('.') {
        return;
    }
    let Some((pkg, _)) = fqcn.rsplit_once('.') else {
        return;
    };
    if pkg == "java.lang" || pkg == current_pkg {
        return;
    }
    imports.insert(fqcn.replace('$', "."));
}

fn emit_block_insns(
    block: &BasicBlock,
    skip_last_branch: bool,
    ctx: &mut EmitCtx<'_>,
    w: &mut SourceWriter,
) {
    let len = block.insns.len();
    for (i, insn) in block.insns.iter().enumerate() {
        if skip_last_branch && i + 1 == len && (insn.op == Op::Branch || insn.op == Op::Switch) {
            continue;
        }
        if let Some(stmt) = format_insn(insn, ctx) {
            w.writeln(&stmt);
        }
    }
}

fn assign_stmt(insn: &Instruction, rhs: String, ctx: &mut EmitCtx<'_>) -> String {
    let Some(r) = &insn.dst else {
        return format!("{rhs};");
    };
    let name = fmt_reg(r, ctx);
    let is_param = r.version == Some(0) && ctx.param_names.contains_key(&r.index);
    if !is_param
        && r.ty != ValueType::VOID
        && !r.ty.is_unresolved()
        && ctx.declared.insert(name.clone())
    {
        format!("{} {name} = {rhs};", r.ty)
    } else {
        format!("{name} = {rhs};")
    }
}

fn format_insn(insn: &Instruction, ctx: &mut EmitCtx<'_>) -> Option<String> {
    match insn.op {
        Op::Nop | Op::Phi | Op::Jump | Op::Branch => None,
        Op::Return => match insn.operands.first() {
            Some(op) => Some(format!("return {};", fmt_operand(op, ctx))),
            None => Some("return;".into()),
        },
        Op::Throw => Some(format!(
            "throw {};",
            insn.operands
                .first()
                .map(|o| fmt_operand(o, ctx))
                .unwrap_or_default()
        )),
        Op::Const | Op::Copy | Op::ConstStr => {
            let rhs = insn
                .operands
                .first()
                .map(|o| fmt_operand(o, ctx))
                .unwrap_or_default();
            Some(assign_stmt(insn, rhs, ctx))
        }
        Op::ConstClass => {
            let rhs = format!(
                "{}.class",
                insn.operands
                    .first()
                    .map(|o| fmt_operand(o, ctx))
                    .unwrap_or_default()
            );
            Some(assign_stmt(insn, rhs, ctx))
        }
        Op::NewObject => {
            let rhs = format!(
                "new {}()",
                insn.operands
                    .first()
                    .map(|o| fmt_operand(o, ctx))
                    .unwrap_or_default()
            );
            Some(assign_stmt(insn, rhs, ctx))
        }
        Op::Construct => {
            let expr = fmt_construct_expr(insn, ctx);
            Some(assign_stmt(insn, expr, ctx))
        }
        Op::NewArray => {
            let rhs = format!(
                "new {}[{}]",
                insn.operands
                    .get(1)
                    .map(|o| fmt_operand(o, ctx))
                    .unwrap_or_default(),
                insn.operands
                    .first()
                    .map(|o| fmt_operand(o, ctx))
                    .unwrap_or_default(),
            );
            Some(assign_stmt(insn, rhs, ctx))
        }
        Op::ArrayLen => {
            let rhs = format!(
                "{}.length",
                insn.operands
                    .first()
                    .map(|o| fmt_operand(o, ctx))
                    .unwrap_or_default()
            );
            Some(assign_stmt(insn, rhs, ctx))
        }
        Op::ArrayLoad => {
            let rhs = format!(
                "{}[{}]",
                insn.operands
                    .first()
                    .map(|o| fmt_operand(o, ctx))
                    .unwrap_or_default(),
                insn.operands
                    .get(1)
                    .map(|o| fmt_operand(o, ctx))
                    .unwrap_or_default(),
            );
            Some(assign_stmt(insn, rhs, ctx))
        }
        Op::ArrayStore => Some(format!(
            "{}[{}] = {};",
            insn.operands
                .first()
                .map(|o| fmt_operand(o, ctx))
                .unwrap_or_default(),
            insn.operands
                .get(1)
                .map(|o| fmt_operand(o, ctx))
                .unwrap_or_default(),
            insn.operands
                .get(2)
                .map(|o| fmt_operand(o, ctx))
                .unwrap_or_default(),
        )),
        Op::CheckCast => {
            let rhs = format!(
                "({}) {}",
                insn.operands
                    .get(1)
                    .map(|o| fmt_operand(o, ctx))
                    .unwrap_or_default(),
                insn.operands
                    .first()
                    .map(|o| fmt_operand(o, ctx))
                    .unwrap_or_default(),
            );
            Some(assign_stmt(insn, rhs, ctx))
        }
        Op::InstanceOf => {
            let rhs = format!(
                "{} instanceof {}",
                insn.operands
                    .first()
                    .map(|o| fmt_operand(o, ctx))
                    .unwrap_or_default(),
                insn.operands
                    .get(1)
                    .map(|o| fmt_operand(o, ctx))
                    .unwrap_or_default(),
            );
            Some(assign_stmt(insn, rhs, ctx))
        }
        Op::Neg => {
            let rhs = format!(
                "-{}",
                insn.operands
                    .first()
                    .map(|o| fmt_operand(o, ctx))
                    .unwrap_or_default()
            );
            Some(assign_stmt(insn, rhs, ctx))
        }
        Op::Not => {
            let rhs = format!(
                "~{}",
                insn.operands
                    .first()
                    .map(|o| fmt_operand(o, ctx))
                    .unwrap_or_default()
            );
            Some(assign_stmt(insn, rhs, ctx))
        }
        Op::Cast => {
            let rhs = format!(
                "({}) {}",
                insn.dst
                    .as_ref()
                    .map(|r| r.ty.to_string())
                    .unwrap_or_else(|| "var".into()),
                insn.operands
                    .first()
                    .map(|o| fmt_operand(o, ctx))
                    .unwrap_or_default(),
            );
            Some(assign_stmt(insn, rhs, ctx))
        }
        Op::Binary => {
            let op_str = match insn.payload {
                OpPayload::Binary(b) => fmt_binary(b),
                _ => "?",
            };
            let rhs = format!(
                "{} {} {}",
                insn.operands
                    .first()
                    .map(|o| fmt_operand(o, ctx))
                    .unwrap_or_default(),
                op_str,
                insn.operands
                    .get(1)
                    .map(|o| fmt_operand(o, ctx))
                    .unwrap_or_default(),
            );
            Some(assign_stmt(insn, rhs, ctx))
        }
        Op::FieldLoad => {
            let target = match &insn.payload {
                OpPayload::Field { target } => target.as_str(),
                _ => "?",
            };
            let rhs = format!(
                "{}.{}",
                insn.operands
                    .first()
                    .map(|o| fmt_operand(o, ctx))
                    .unwrap_or_default(),
                target
            );
            Some(assign_stmt(insn, rhs, ctx))
        }
        Op::FieldStore => {
            let target = match &insn.payload {
                OpPayload::Field { target } => target.as_str(),
                _ => "?",
            };
            Some(format!(
                "{}.{} = {};",
                insn.operands
                    .get(1)
                    .map(|o| fmt_operand(o, ctx))
                    .unwrap_or_default(),
                target,
                insn.operands
                    .first()
                    .map(|o| fmt_operand(o, ctx))
                    .unwrap_or_default(),
            ))
        }
        Op::StaticLoad => {
            let target = match &insn.payload {
                OpPayload::Field { target } => target.as_str(),
                _ => "?",
            };
            Some(assign_stmt(insn, target.to_string(), ctx))
        }
        Op::StaticStore => {
            let target = match &insn.payload {
                OpPayload::Field { target } => target.as_str(),
                _ => "?",
            };
            Some(format!(
                "{} = {};",
                target,
                insn.operands
                    .first()
                    .map(|o| fmt_operand(o, ctx))
                    .unwrap_or_default()
            ))
        }
        Op::Call => {
            let expr = fmt_call_expr(insn, ctx);
            if insn.dst.is_some() {
                Some(assign_stmt(insn, expr, ctx))
            } else {
                Some(format!("{expr};"))
            }
        }
        Op::CallResult => Some(assign_stmt(insn, "<result>".into(), ctx)),
        Op::CatchException => Some(assign_stmt(insn, "<exception>".into(), ctx)),
        Op::MonitorEnter => Some(format!(
            "monitorenter({});",
            insn.operands
                .first()
                .map(|o| fmt_operand(o, ctx))
                .unwrap_or_default()
        )),
        Op::MonitorExit => Some(format!(
            "monitorexit({});",
            insn.operands
                .first()
                .map(|o| fmt_operand(o, ctx))
                .unwrap_or_default()
        )),
        _ => Some(format!("<{:?}>;", insn.op)),
    }
}

fn fmt_reg(r: &Reg, ctx: &EmitCtx<'_>) -> String {
    if r.version == Some(0)
        && let Some(name) = ctx.param_names.get(&r.index)
    {
        return name.clone();
    }
    match r.version {
        Some(v) => format!("v{}_{v}", r.index),
        None => format!("v{}", r.index),
    }
}

fn fmt_operand(op: &Operand, ctx: &EmitCtx<'_>) -> String {
    match op {
        Operand::Reg(r) => fmt_reg(r, ctx),
        Operand::Int(v) => v.to_string(),
        Operand::Str(s) => format!("{s:?}"),
        Operand::Type(t) => t.to_string(),
        Operand::Expr(inner) => fmt_expr(inner, ctx),
    }
}

fn fmt_expr(insn: &Instruction, ctx: &EmitCtx<'_>) -> String {
    match insn.op {
        Op::Const | Op::Copy | Op::ConstStr => insn
            .operands
            .first()
            .map(|o| fmt_operand(o, ctx))
            .unwrap_or_default(),
        Op::ConstClass => format!(
            "{}.class",
            insn.operands
                .first()
                .map(|o| fmt_operand(o, ctx))
                .unwrap_or_default()
        ),
        Op::Construct => fmt_construct_expr(insn, ctx),
        Op::Binary => {
            let op_str = match insn.payload {
                OpPayload::Binary(b) => fmt_binary(b),
                _ => "?",
            };
            format!(
                "({} {} {})",
                insn.operands
                    .first()
                    .map(|o| fmt_operand(o, ctx))
                    .unwrap_or_default(),
                op_str,
                insn.operands
                    .get(1)
                    .map(|o| fmt_operand(o, ctx))
                    .unwrap_or_default(),
            )
        }
        Op::Neg => format!(
            "-{}",
            insn.operands
                .first()
                .map(|o| fmt_operand(o, ctx))
                .unwrap_or_default()
        ),
        Op::Not => format!(
            "~{}",
            insn.operands
                .first()
                .map(|o| fmt_operand(o, ctx))
                .unwrap_or_default()
        ),
        Op::Cast => format!(
            "(({}) {})",
            insn.dst
                .as_ref()
                .map(|r| r.ty.to_string())
                .unwrap_or_else(|| "var".into()),
            insn.operands
                .first()
                .map(|o| fmt_operand(o, ctx))
                .unwrap_or_default(),
        ),
        Op::CheckCast => format!(
            "(({}) {})",
            insn.operands
                .get(1)
                .map(|o| fmt_operand(o, ctx))
                .unwrap_or_default(),
            insn.operands
                .first()
                .map(|o| fmt_operand(o, ctx))
                .unwrap_or_default(),
        ),
        Op::InstanceOf => format!(
            "({} instanceof {})",
            insn.operands
                .first()
                .map(|o| fmt_operand(o, ctx))
                .unwrap_or_default(),
            insn.operands
                .get(1)
                .map(|o| fmt_operand(o, ctx))
                .unwrap_or_default(),
        ),
        Op::ArrayLen => format!(
            "{}.length",
            insn.operands
                .first()
                .map(|o| fmt_operand(o, ctx))
                .unwrap_or_default()
        ),
        Op::ArrayLoad => format!(
            "{}[{}]",
            insn.operands
                .first()
                .map(|o| fmt_operand(o, ctx))
                .unwrap_or_default(),
            insn.operands
                .get(1)
                .map(|o| fmt_operand(o, ctx))
                .unwrap_or_default(),
        ),
        Op::FieldLoad => {
            let target = match &insn.payload {
                OpPayload::Field { target } => target.as_str(),
                _ => "?",
            };
            format!(
                "{}.{}",
                insn.operands
                    .first()
                    .map(|o| fmt_operand(o, ctx))
                    .unwrap_or_default(),
                target
            )
        }
        Op::StaticLoad => match &insn.payload {
            OpPayload::Field { target } => target.clone(),
            _ => "?".into(),
        },
        Op::Call => fmt_call_expr(insn, ctx),
        _ => format!("<{:?}>", insn.op),
    }
}

fn fmt_construct_expr(insn: &Instruction, ctx: &EmitCtx<'_>) -> String {
    let target = match &insn.payload {
        OpPayload::Call { target, .. } => target.as_str(),
        _ => "Object",
    };
    let head = target.split('(').next().unwrap_or(target);
    let owner = head.rsplit_once('.').map(|(o, _)| o).unwrap_or(head);
    let short_owner = owner.rsplit('.').next().unwrap_or(owner);
    let args: Vec<String> = insn.operands.iter().map(|o| fmt_operand(o, ctx)).collect();
    format!("new {short_owner}({})", args.join(", "))
}

fn fmt_call_expr(insn: &Instruction, ctx: &EmitCtx<'_>) -> String {
    let (target, kind) = match &insn.payload {
        OpPayload::Call { target, kind, .. } => (target.as_str(), *kind),
        _ => ("call", CallKind::Static),
    };

    let head = target.split('(').next().unwrap_or(target);
    let (owner, method_name) = head.rsplit_once('.').unwrap_or(("", head));
    let short_owner = owner.rsplit('.').next().unwrap_or(owner);

    if method_name == "<init>" {
        let recv = insn
            .operands
            .first()
            .map(|o| fmt_operand(o, ctx))
            .unwrap_or_default();
        let args: Vec<String> = insn
            .operands
            .iter()
            .skip(1)
            .map(|o| fmt_operand(o, ctx))
            .collect();
        if ctx.in_constructor && recv == "this" {
            if owner == ctx.class_name {
                return format!("this({})", args.join(", "));
            }
            return format!("super({})", args.join(", "));
        }
        return format!("new {short_owner}({})", args.join(", "));
    }

    if kind == CallKind::Static || insn.operands.is_empty() {
        let args: Vec<String> = insn.operands.iter().map(|o| fmt_operand(o, ctx)).collect();
        return format!("{short_owner}.{method_name}({})", args.join(", "));
    }

    let recv = fmt_operand(&insn.operands[0], ctx);
    let args: Vec<String> = insn
        .operands
        .iter()
        .skip(1)
        .map(|o| fmt_operand(o, ctx))
        .collect();
    if kind == CallKind::Super {
        format!("super.{method_name}({})", args.join(", "))
    } else {
        format!("{recv}.{method_name}({})", args.join(", "))
    }
}

fn fmt_cond(c: Cond) -> &'static str {
    match c {
        Cond::Eq => "==",
        Cond::Ne => "!=",
        Cond::Lt => "<",
        Cond::Le => "<=",
        Cond::Gt => ">",
        Cond::Ge => ">=",
    }
}

fn fmt_binary(b: BinaryOp) -> &'static str {
    match b {
        BinaryOp::Add => "+",
        BinaryOp::Sub => "-",
        BinaryOp::Mul => "*",
        BinaryOp::Div => "/",
        BinaryOp::Rem => "%",
        BinaryOp::Shl => "<<",
        BinaryOp::Shr => ">>",
        BinaryOp::UShr => ">>>",
        BinaryOp::And => "&",
        BinaryOp::Or => "|",
        BinaryOp::Xor => "^",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{ClassId, MethodId, Modifiers};
    use crate::pass::Pass;
    use crate::pass::block_splitter::BlockSplitterPass;
    use crate::pass::dom_tree::DomTreePass;
    use crate::pass::region::RegionPass;
    use crate::pass::ssa::SsaPass;
    use crate::pass::type_infer::TypeInferPass;

    #[test]
    fn emits_structured_java_class() {
        let mut cls = ClassDef::new(ClassId(0), "com.example.Demo".into(), Modifiers::PUBLIC);
        let mut m = MethodDef::new(
            MethodId(0),
            "pick".into(),
            Modifiers::PUBLIC | Modifiers::STATIC,
        );
        m.return_type = ValueType::INT;
        m.param_types = vec![ValueType::INT];
        m.reg_count = 2;
        m.in_regs = 1;

        let mut br = Instruction::new(Op::Branch, 0);
        br.payload = OpPayload::Cond(Cond::Eq);
        br.operands.push(Operand::Reg(Reg {
            index: 1,
            version: None,
            ty: ValueType::INT,
        }));
        br.operands.push(Operand::Int(0));
        br.operands.push(Operand::Int(4));

        let mut c1 = Instruction::new(Op::Const, 2);
        c1.dst = Some(Reg {
            index: 0,
            version: None,
            ty: ValueType::INT,
        });
        c1.operands.push(Operand::Int(1));

        let mut jmp = Instruction::new(Op::Jump, 3);
        jmp.operands.push(Operand::Int(5));

        let mut c2 = Instruction::new(Op::Const, 4);
        c2.dst = Some(Reg {
            index: 0,
            version: None,
            ty: ValueType::INT,
        });
        c2.operands.push(Operand::Int(2));

        let mut ret = Instruction::new(Op::Return, 5);
        ret.operands.push(Operand::Reg(Reg {
            index: 0,
            version: None,
            ty: ValueType::INT,
        }));

        let mut blk = BasicBlock::new(crate::ir::BlockId(0), 0);
        blk.insns = vec![br, c1, jmp, c2, ret];
        m.blocks.push(blk);

        BlockSplitterPass.run_method(&mut m).unwrap();
        DomTreePass.run_method(&mut m).unwrap();
        SsaPass.run_method(&mut m).unwrap();
        TypeInferPass.run_method(&mut m).unwrap();
        RegionPass.run_method(&mut m).unwrap();

        cls.methods.push(m);
        let src = emit_class(&cls);
        assert!(src.contains("package com.example;"));
        assert!(src.contains("public class Demo {"));
        assert!(src.contains("public static int pick(int p0) {"));
        assert!(src.contains("if (p0 == 0) {"));
        assert!(src.contains("int v0_1 = 1;"));
        assert!(src.contains("} else {"));
        assert!(src.contains("return v0_3;"));
    }
}
