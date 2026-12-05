use crate::codegen::SourceWriter;
use crate::ir::{
    BasicBlock, BinaryOp, CallKind, ClassDef, ClassKind, Cond, ConstValue, Instruction, MethodDef,
    Op, OpPayload, Operand, Primitive, Reg, Region, ValueType,
};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::fmt::Write as _;

pub fn is_kotlin_class(cls: &ClassDef) -> bool {
    if cls
        .source_file
        .as_deref()
        .is_some_and(|s| s.ends_with(".kt"))
    {
        return true;
    }
    if cls
        .fields
        .iter()
        .any(|f| f.name == "$stable" || (f.name == "INSTANCE" && f.modifiers.is_static()))
    {
        return true;
    }
    for m in &cls.methods {
        if is_composable_method(m) {
            return true;
        }
        for blk in &m.blocks {
            for insn in &blk.insns {
                if let OpPayload::Call { target, .. } = &insn.payload
                    && target.starts_with("kotlin.jvm.internal.Intrinsics.")
                {
                    return true;
                }
            }
        }
    }
    false
}

pub fn is_composable_method(method: &MethodDef) -> bool {
    method
        .param_types
        .iter()
        .any(|t| matches!(t, ValueType::Object(n) if n == "androidx.compose.runtime.Composer"))
}

fn extract_str_literal(op: &Operand) -> Option<&str> {
    match op {
        Operand::Str(s) => Some(s.as_str()),
        Operand::Expr(inner) if inner.op == Op::ConstStr => match inner.operands.first() {
            Some(Operand::Str(s)) => Some(s.as_str()),
            _ => None,
        },
        _ => None,
    }
}

pub fn recover_param_names(method: &MethodDef) -> HashMap<usize, String> {
    let param_map = method.param_reg_map();
    let this_reg = param_map
        .iter()
        .find_map(|(r, p)| if p.is_none() { Some(*r) } else { None });
    let reg_to_param: HashMap<u16, usize> = param_map
        .into_iter()
        .filter_map(|(r, p)| p.map(|idx| (r, idx)))
        .collect();
    let mut recovered = HashMap::new();
    let mut used_names = HashSet::new();

    for blk in &method.blocks {
        for insn in &blk.insns {
            if insn.op == Op::Call
                && let OpPayload::Call { target, .. } = &insn.payload
                && target.starts_with("kotlin.jvm.internal.Intrinsics.checkNotNullParameter(")
                && let Some(Operand::Reg(r)) = insn.operands.first()
                && let Some(name) = insn.operands.get(1).and_then(extract_str_literal)
                && let Some(&p_idx) = reg_to_param.get(&r.index)
                && !name.is_empty()
                && used_names.insert(name.to_string())
            {
                recovered.entry(p_idx).or_insert_with(|| name.to_string());
            }
        }
    }

    if method.is_constructor()
        && let Some(this_r) = this_reg
    {
        for blk in &method.blocks {
            for insn in &blk.insns {
                if insn.op == Op::FieldStore
                    && let OpPayload::Field { target } = &insn.payload
                    && let Some(Operand::Reg(val)) = insn.operands.first()
                    && val.version.is_none_or(|v| v == 0)
                    && let Some(&p_idx) = reg_to_param.get(&val.index)
                    && let Some(Operand::Reg(recv)) = insn.operands.get(1)
                    && recv.index == this_r
                    && recv.version.is_none_or(|v| v == 0)
                {
                    let field_name = target
                        .split(':')
                        .next()
                        .unwrap_or(target)
                        .rsplit('.')
                        .next()
                        .unwrap_or("");
                    if !field_name.is_empty()
                        && !field_name.contains('$')
                        && !recovered.contains_key(&p_idx)
                        && used_names.insert(field_name.to_string())
                    {
                        recovered.insert(p_idx, field_name.to_string());
                    }
                }
            }
        }
    }

    recovered
}

pub fn is_kotlin_intrinsics_noise(insn: &Instruction) -> bool {
    insn.op == Op::Call
        && matches!(
            &insn.payload,
            OpPayload::Call { target, .. }
                if target.starts_with("kotlin.jvm.internal.Intrinsics.checkNotNullParameter(")
        )
}

fn is_coroutine_noise(insn: &Instruction) -> bool {
    insn.op == Op::Call
        && matches!(
            &insn.payload,
            OpPayload::Call { target, .. }
                if target.starts_with("kotlin.ResultKt.throwOnFailure(")
        )
}

fn is_compose_boilerplate(insn: &Instruction) -> bool {
    let OpPayload::Call { target, .. } = &insn.payload else {
        return false;
    };
    let head = target.split('(').next().unwrap_or(target);
    matches!(
        head,
        "androidx.compose.runtime.ComposerKt.isTraceInProgress"
            | "androidx.compose.runtime.ComposerKt.traceEventStart"
            | "androidx.compose.runtime.ComposerKt.traceEventEnd"
            | "androidx.compose.runtime.ComposerKt.sourceInformation"
            | "androidx.compose.runtime.ComposerKt.sourceInformationMarkerStart"
            | "androidx.compose.runtime.ComposerKt.sourceInformationMarkerEnd"
            | "androidx.compose.runtime.Composer.startRestartGroup"
            | "androidx.compose.runtime.Composer.endRestartGroup"
            | "androidx.compose.runtime.Composer.startReplaceGroup"
            | "androidx.compose.runtime.Composer.endReplaceGroup"
            | "androidx.compose.runtime.Composer.startReplaceableGroup"
            | "androidx.compose.runtime.Composer.endReplaceableGroup"
            | "androidx.compose.runtime.ScopeUpdateScope.updateScope"
    )
}

fn is_suspend_method(method: &MethodDef) -> bool {
    !method.is_constructor()
        && !method.is_static_init()
        && method.name != "create"
        && method.param_types.last().is_some_and(
            |t| matches!(t, ValueType::Object(n) if n == "kotlin.coroutines.Continuation"),
        )
}

struct KtEmitCtx<'a> {
    class_name: &'a str,
    in_constructor: bool,
    is_composable: bool,
    return_type: ValueType,
    param_names: HashMap<u16, String>,
    local_names: HashMap<(u16, Option<u32>), String>,
    declared: HashSet<(u16, Option<u32>)>,
    zero_regs: HashSet<(u16, Option<u32>)>,
    phi_copies: HashMap<u32, Vec<(Reg, Operand)>>,
    resources: &'a HashMap<u32, String>,
}

pub(crate) fn suggest_java_var_base(ty: &ValueType) -> Option<String> {
    match ty {
        ValueType::Primitive(p) => match p {
            Primitive::Void => None,
            Primitive::Bool => Some("flag".to_string()),
            Primitive::Byte | Primitive::Short | Primitive::Char | Primitive::Int => {
                Some("i".to_string())
            }
            Primitive::Long => Some("l".to_string()),
            Primitive::Float => Some("f".to_string()),
            Primitive::Double => Some("d".to_string()),
        },
        ValueType::Object(fqcn) => {
            let short = fqcn.rsplit('.').next().unwrap_or(fqcn);
            let clean = short.rsplit('$').next().unwrap_or(short);
            if clean == "String" {
                return Some("str".to_string());
            }
            let mut chars = clean.chars();
            let first = chars.next()?;
            if !first.is_ascii_alphabetic() {
                if clean.chars().all(|c| c.is_ascii_digit()) {
                    return Some("obj".to_string());
                }
                return None;
            }
            let mut name = String::with_capacity(clean.len());
            name.push(first.to_ascii_lowercase());
            name.extend(chars);
            if matches!(
                name.as_str(),
                "class"
                    | "if"
                    | "else"
                    | "return"
                    | "for"
                    | "while"
                    | "do"
                    | "switch"
                    | "case"
                    | "default"
                    | "new"
                    | "this"
                    | "super"
                    | "int"
                    | "long"
                    | "boolean"
                    | "byte"
                    | "short"
                    | "char"
                    | "float"
                    | "double"
                    | "void"
            ) {
                name.push_str("Val");
            }
            Some(name)
        }
        ValueType::Array(_) => Some("arr".to_string()),
        _ => None,
    }
}

fn suggest_var_base(ty: &ValueType) -> Option<String> {
    match ty {
        ValueType::Primitive(p) => match p {
            Primitive::Void => None,
            Primitive::Bool => Some("flag".to_string()),
            Primitive::Byte | Primitive::Short | Primitive::Char | Primitive::Int => {
                Some("i".to_string())
            }
            Primitive::Long => Some("l".to_string()),
            Primitive::Float => Some("f".to_string()),
            Primitive::Double => Some("d".to_string()),
        },
        ValueType::Object(fqcn) => {
            let short = fqcn.rsplit('.').next().unwrap_or(fqcn);
            let clean = short.rsplit('$').next().unwrap_or(short);
            if clean == "String" {
                return Some("str".to_string());
            }
            let mut chars = clean.chars();
            let first = chars.next()?;
            if !first.is_ascii_alphabetic() {
                if clean.chars().all(|c| c.is_ascii_digit()) {
                    return Some("lambda".to_string());
                }
                return None;
            }
            let mut name = String::with_capacity(clean.len());
            name.push(first.to_ascii_lowercase());
            name.extend(chars);
            if matches!(
                name.as_str(),
                "val"
                    | "var"
                    | "fun"
                    | "class"
                    | "object"
                    | "when"
                    | "if"
                    | "else"
                    | "return"
                    | "in"
                    | "is"
                    | "as"
            ) {
                name.push_str("Val");
            }
            Some(name)
        }
        ValueType::Array(_) => Some("arr".to_string()),
        _ => None,
    }
}

impl<'a> KtEmitCtx<'a> {
    fn new(
        class_name: &'a str,
        method: &MethodDef,
        recovered: &HashMap<usize, String>,
        resources: &'a HashMap<u32, String>,
    ) -> (Self, Vec<Reg>) {
        let mut param_names = HashMap::new();
        let mut used_names: HashSet<String> = HashSet::new();
        let composer_idx = method.param_types.iter().position(
            |t| matches!(t, ValueType::Object(n) if n == "androidx.compose.runtime.Composer"),
        );

        for (reg_idx, p_idx) in method.param_reg_map() {
            let name = match p_idx {
                None => "this".to_string(),
                Some(i) => {
                    if let Some(dbg_name) = method.param_names.get(i).and_then(|n| n.as_ref()) {
                        dbg_name.clone()
                    } else if let Some(rec) = recovered.get(&i) {
                        rec.clone()
                    } else if Some(i) == composer_idx {
                        "$composer".to_string()
                    } else if composer_idx.is_some_and(|ci| i == ci + 1) {
                        "$changed".to_string()
                    } else if composer_idx.is_some_and(|ci| i == ci + 2) {
                        "$default".to_string()
                    } else {
                        format!("p{i}")
                    }
                }
            };
            used_names.insert(name.clone());
            param_names.insert(reg_idx, name);
        }

        let mut local_names: HashMap<(u16, Option<u32>), String> = HashMap::new();
        let mut assign_local = |r: &Reg| {
            if r.version == Some(0) && param_names.contains_key(&r.index) {
                return;
            }
            let key = (r.index, r.version);
            if local_names.contains_key(&key) {
                return;
            }
            if let Some(base) = suggest_var_base(&r.ty) {
                let mut candidate = base.clone();
                let mut suffix = 2usize;
                while !used_names.insert(candidate.clone()) {
                    candidate = format!("{base}{suffix}");
                    suffix += 1;
                }
                local_names.insert(key, candidate);
            }
        };

        let mut zero_regs: HashSet<(u16, Option<u32>)> = HashSet::new();
        for blk in &method.blocks {
            for insn in &blk.insns {
                if let Some(dst) = &insn.dst {
                    assign_local(dst);
                    let is_zero = match insn.op {
                        Op::Const => matches!(insn.operands.first(), Some(Operand::Int(0))),
                        Op::Copy => match insn.operands.first() {
                            Some(Operand::Int(0)) => true,
                            Some(Operand::Reg(src)) => {
                                zero_regs.contains(&(src.index, src.version))
                            }
                            _ => false,
                        },
                        _ => false,
                    };
                    if is_zero {
                        zero_regs.insert((dst.index, dst.version));
                    }
                }
            }
        }

        let mut phi_copies: HashMap<u32, Vec<(Reg, Operand)>> = HashMap::new();
        let mut phi_decls: Vec<Reg> = Vec::new();
        let mut seen_decls: HashSet<(u16, Option<u32>)> = HashSet::new();

        for blk in &method.blocks {
            for insn in &blk.insns {
                if insn.op != Op::Phi {
                    break;
                }
                let Some(dst) = &insn.dst else {
                    continue;
                };
                if dst.ty != ValueType::VOID
                    && !dst.ty.is_unresolved()
                    && seen_decls.insert((dst.index, dst.version))
                {
                    phi_decls.push(dst.clone());
                }
                for (pred_id, src_op) in blk.preds.iter().zip(insn.operands.iter()) {
                    if let Operand::Reg(r) = src_op
                        && r.index == dst.index
                        && r.version == dst.version
                    {
                        continue;
                    }
                    phi_copies
                        .entry(pred_id.0)
                        .or_default()
                        .push((dst.clone(), src_op.clone()));
                }
            }
        }

        let ctx = Self {
            class_name,
            in_constructor: method.is_constructor(),
            is_composable: composer_idx.is_some(),
            return_type: method.return_type.clone(),
            param_names,
            local_names,
            declared: seen_decls,
            zero_regs,
            phi_copies,
            resources,
        };
        (ctx, phi_decls)
    }
}

pub fn emit_kotlin_class(cls: &ClassDef) -> String {
    let empty = HashMap::new();
    emit_kotlin_class_with_resources(cls, &empty)
}

pub fn emit_kotlin_class_with_resources(
    cls: &ClassDef,
    resources: &HashMap<u32, String>,
) -> String {
    let mut w = SourceWriter::new();
    if !cls.package.is_empty() {
        let _ = write!(w, "package {}", cls.package);
        w.newline();
        w.blank_line();
    }

    let imports = collect_imports(cls);
    if !imports.is_empty() {
        for imp in imports {
            let _ = write!(w, "import {imp}");
            w.newline();
        }
        w.blank_line();
    }

    emit_kt_class_body(cls, &mut w, resources);
    w.finish()
}

fn emit_kt_class_body(cls: &ClassDef, w: &mut SourceWriter, resources: &HashMap<u32, String>) {
    let is_object = cls
        .fields
        .iter()
        .any(|f| f.name == "INSTANCE" && f.modifiers.is_static());

    if cls.modifiers.is_private() {
        w.write("private ");
    } else if cls.modifiers.is_protected() {
        w.write("protected ");
    }
    if cls.modifiers.is_abstract() && cls.kind == ClassKind::Class {
        w.write("abstract ");
    }

    let kind_kw = match cls.kind {
        ClassKind::Interface => "interface",
        ClassKind::Enum => "enum class",
        ClassKind::Annotation => "annotation class",
        ClassKind::Class if is_object => "object",
        ClassKind::Class => "class",
    };
    let _ = write!(w, "{kind_kw} {}", cls.short_name);

    let has_super = cls
        .super_class
        .as_deref()
        .is_some_and(|s| s != "java.lang.Object");
    if has_super || !cls.interfaces.is_empty() {
        w.write(" : ");
        let mut first = true;
        if let Some(sup) = &cls.super_class
            && sup != "java.lang.Object"
        {
            write_short_fqcn(w, sup);
            w.write("()");
            first = false;
        }
        for iface in &cls.interfaces {
            if !first {
                w.write(", ");
            }
            write_short_fqcn(w, iface);
            first = false;
        }
    }
    w.open_block();

    for field in &cls.fields {
        if field.name == "INSTANCE" || field.name == "$stable" {
            continue;
        }
        if field.modifiers.is_private() {
            w.write("private ");
        } else if field.modifiers.is_protected() {
            w.write("protected ");
        }
        let kw = if field.modifiers.is_final() {
            "val"
        } else {
            "var"
        };
        let _ = write!(w, "{kw} {}: ", field.name);
        write_kt_type(w, &field.ty);
        if let Some(init) = &field.init {
            w.write(" = ");
            write_const_value(w, init);
        }
        w.newline();
    }

    let mut emitted_method = false;
    for method in &cls.methods {
        if method.is_static_init() && is_empty_static_init(method) {
            continue;
        }
        if emitted_method || !cls.fields.is_empty() {
            w.blank_line();
        }
        emit_kt_method_with_resources(&cls.full_name, method, w, resources);
        emitted_method = true;
    }

    for inner in &cls.nested {
        w.blank_line();
        emit_kt_class_body(inner, w, resources);
    }

    w.close_block();
}

pub fn emit_kt_method(class_name: &str, method: &MethodDef, w: &mut SourceWriter) {
    let empty = HashMap::new();
    emit_kt_method_with_resources(class_name, method, w, &empty);
}

fn emit_kt_method_with_resources(
    class_name: &str,
    method: &MethodDef,
    w: &mut SourceWriter,
    resources: &HashMap<u32, String>,
) {
    let recovered = recover_param_names(method);
    let is_comp = is_composable_method(method);
    let is_susp = is_suspend_method(method);

    if is_comp {
        w.writeln("@Composable");
    }

    if method.is_static_init() {
        w.write("init");
    } else if method.is_constructor() {
        if method.modifiers.is_private() {
            w.write("private ");
        } else if method.modifiers.is_protected() {
            w.write("protected ");
        }
        w.write("constructor(");
        write_kt_params(w, method, &recovered, is_comp, is_susp);
        w.write(")");
    } else {
        if method.modifiers.is_private() {
            w.write("private ");
        } else if method.modifiers.is_protected() {
            w.write("protected ");
        }
        if method.modifiers.is_abstract() {
            w.write("abstract ");
        }
        if is_susp {
            w.write("suspend ");
        }
        let _ = write!(w, "fun {}(", method.name);
        write_kt_params(w, method, &recovered, is_comp, is_susp);
        w.write(")");
        if method.return_type != ValueType::VOID {
            w.write(": ");
            write_kt_type(w, &method.return_type);
        }
    }

    if method.blocks.is_empty() {
        w.newline();
        return;
    }

    let (mut ctx, phi_decls) = KtEmitCtx::new(class_name, method, &recovered, resources);
    let mut ternary_dsts: HashSet<(u16, Option<u32>)> = HashSet::new();
    if let Some(region) = &method.region {
        let mut copy_counts: HashMap<(u16, Option<u32>), usize> = HashMap::new();
        for copies in ctx.phi_copies.values() {
            for (dst, _) in copies {
                *copy_counts.entry((dst.index, dst.version)).or_insert(0) += 1;
            }
        }
        collect_ternary_phi_dsts(
            region,
            &method.blocks,
            &ctx,
            &copy_counts,
            &mut ternary_dsts,
        );
    }
    w.open_block();
    for reg in &phi_decls {
        let key = (reg.index, reg.version);
        if ternary_dsts.contains(&key) {
            ctx.declared.remove(&key);
            continue;
        }
        w.write("var ");
        write_reg(w, reg, &ctx);
        w.write(": ");
        write_kt_type(w, &reg.ty);
        w.newline();
    }
    if let Some(region) = &method.region {
        emit_kt_region(region, &method.blocks, &mut ctx, w, true);
    } else {
        let last = method.blocks.len().saturating_sub(1);
        for (i, block) in method.blocks.iter().enumerate() {
            emit_kt_block_insns(block, false, i == last, &mut ctx, w);
        }
    }
    w.close_block();
}

fn write_kt_params(
    w: &mut SourceWriter,
    method: &MethodDef,
    recovered: &HashMap<usize, String>,
    is_comp: bool,
    is_susp: bool,
) {
    let composer_idx = if is_comp {
        method.param_types.iter().position(
            |t| matches!(t, ValueType::Object(n) if n == "androidx.compose.runtime.Composer"),
        )
    } else {
        None
    };
    let limit = if is_susp && !method.param_types.is_empty() {
        method.param_types.len() - 1
    } else {
        method.param_types.len()
    };

    let mut first = true;
    for (i, ty) in method.param_types.iter().take(limit).enumerate() {
        if composer_idx.is_some_and(|ci| i >= ci) {
            break;
        }
        if !first {
            w.write(", ");
        }
        if let Some(name) = method
            .param_names
            .get(i)
            .and_then(|n| n.as_ref())
            .or_else(|| recovered.get(&i))
        {
            w.write(name);
        } else {
            let _ = write!(w, "p{i}");
        }
        w.write(": ");
        write_kt_type(w, ty);
        first = false;
    }
}

fn write_kt_type(w: &mut SourceWriter, ty: &ValueType) {
    match ty {
        ValueType::Primitive(p) => {
            let s = match p {
                Primitive::Void => "Unit",
                Primitive::Bool => "Boolean",
                Primitive::Byte => "Byte",
                Primitive::Short => "Short",
                Primitive::Char => "Char",
                Primitive::Int => "Int",
                Primitive::Long => "Long",
                Primitive::Float => "Float",
                Primitive::Double => "Double",
            };
            w.write(s);
        }
        ValueType::Object(name) => write_short_fqcn(w, name),
        ValueType::Array(elem) => {
            w.write("Array<");
            write_kt_type(w, elem);
            w.write(">");
        }
        ValueType::Generic { base, params } => {
            write_short_fqcn(w, base);
            w.write("<");
            for (i, p) in params.iter().enumerate() {
                if i > 0 {
                    w.write(", ");
                }
                write_kt_type(w, p);
            }
            w.write(">");
        }
        _ => {
            let _ = write!(w, "{ty}");
        }
    }
}

fn write_short_fqcn(w: &mut SourceWriter, fqcn: &str) {
    let short = fqcn.rsplit('.').next().unwrap_or(fqcn);
    for ch in short.chars() {
        if ch == '$' {
            w.write(".");
        } else {
            let _ = w.write_char(ch);
        }
    }
}

fn emit_kt_region(
    region: &Region,
    blocks: &[BasicBlock],
    ctx: &mut KtEmitCtx<'_>,
    w: &mut SourceWriter,
    is_tail: bool,
) {
    match region {
        Region::Seq(items) => {
            let last = items.len().saturating_sub(1);
            for (i, item) in items.iter().enumerate() {
                emit_kt_region(item, blocks, ctx, w, is_tail && i == last);
            }
        }
        Region::Block(id) => {
            if let Some(blk) = blocks.get(id.0 as usize) {
                emit_kt_block_insns(blk, false, is_tail, ctx, w);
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
                emit_kt_block_insns(blk, true, false, ctx, w);
            }
            if ctx.is_composable
                && let Some(else_reg) = else_region
                && is_compose_changed_cond(lhs, ctx)
                && is_compose_skip_region(else_reg, blocks)
            {
                emit_kt_region(then_region, blocks, ctx, w, is_tail);
                return;
            }
            let mut cur_then = then_region.as_ref();
            let then_empty = is_region_empty(cur_then, blocks, ctx);
            let else_empty = else_region
                .as_ref()
                .is_none_or(|r| is_region_empty(r, blocks, ctx));
            if then_empty && else_empty {
                return;
            }
            if then_empty && let Some(else_reg) = else_region {
                if let Some(else_reg) = else_region
                    && let Some((dst, t_val, e_val)) =
                        try_extract_ternary(cur_then, else_reg, blocks, ctx)
                {
                    if ctx.declared.insert((dst.index, dst.version)) {
                        w.write("val ");
                    }
                    write_reg(w, &dst, ctx);
                    w.write(" = if (");
                    write_cond_expr(w, *cond, lhs, rhs, ctx);
                    w.write(") ");
                    write_typed_operand(w, &t_val, &dst.ty, ctx);
                    w.write(" else ");
                    write_typed_operand(w, &e_val, &dst.ty, ctx);
                    w.newline();
                    return;
                }
                w.write("if (");
                write_cond_expr(w, invert_cond(*cond), lhs, rhs, ctx);
                w.write(")");
                w.open_block();
                emit_kt_region(else_reg, blocks, ctx, w, is_tail);
                w.close_block();
                return;
            }
            if let Some(else_reg) = else_region
                && let Some((dst, t_val, e_val)) =
                    try_extract_ternary(cur_then, else_reg, blocks, ctx)
            {
                if ctx.declared.insert((dst.index, dst.version)) {
                    w.write("val ");
                }
                write_reg(w, &dst, ctx);
                w.write(" = if (");
                write_cond_expr(w, *cond, lhs, rhs, ctx);
                w.write(") ");
                write_typed_operand(w, &t_val, &dst.ty, ctx);
                w.write(" else ");
                write_typed_operand(w, &e_val, &dst.ty, ctx);
                w.newline();
                return;
            }
            w.write("if (");
            write_cond_expr(w, *cond, lhs, rhs, ctx);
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
                w.write(" && ");
                write_cond_expr(w, *ic, il, ir, ctx);
                cur_then = it.as_ref();
            }
            w.write(")");
            w.open_block();
            emit_kt_region(cur_then, blocks, ctx, w, false);
            if let Some(else_reg) = else_region
                && !else_empty
            {
                if region_ends_with_exit(cur_then, blocks) {
                    w.close_block();
                    emit_kt_region(else_reg, blocks, ctx, w, is_tail);
                    return;
                } else if let Some(inner_if) = unwrap_single_if(else_reg, blocks, ctx) {
                    w.dedent();
                    w.write("} else ");
                    emit_kt_region(inner_if, blocks, ctx, w, is_tail);
                    return;
                } else {
                    w.dedent();
                    w.write("} else");
                    w.open_block();
                    emit_kt_region(else_reg, blocks, ctx, w, false);
                }
            }
            w.close_block();
        }
        Region::Loop { cond, body, .. } => {
            match cond {
                Some((c, lhs, rhs)) => {
                    w.write("while (");
                    write_cond_expr(w, *c, lhs, rhs, ctx);
                    w.write(")");
                }
                None => {
                    w.write("while (true)");
                }
            }
            w.open_block();
            emit_kt_region(body, blocks, ctx, w, false);
            w.close_block();
        }
        Region::DoWhile { cond, body } => {
            w.write("do");
            w.open_block();
            emit_kt_region(body, blocks, ctx, w, false);
            w.dedent();
            w.write("} while (");
            write_cond_expr(w, cond.0, &cond.1, &cond.2, ctx);
            w.write(")");
            w.newline();
        }
        Region::Break => {
            w.writeln("break");
        }
        Region::Continue => {
            w.writeln("continue");
        }
        Region::Switch {
            cond_block,
            value,
            cases,
            default,
        } => {
            if let Some(blk) = blocks.get(cond_block.0 as usize) {
                emit_kt_block_insns(blk, true, false, ctx, w);
            }
            w.write("when (");
            write_operand(w, value, ctx);
            w.write(")");
            w.open_block();
            for (keys, reg) in cases {
                for (i, k) in keys.iter().enumerate() {
                    if i > 0 {
                        w.write(", ");
                    }
                    let _ = write!(w, "{k}");
                }
                w.write(" ->");
                w.open_block();
                emit_kt_region(reg, blocks, ctx, w, false);
                w.close_block();
            }
            if let Some(def) = default {
                w.write("else ->");
                w.open_block();
                emit_kt_region(def, blocks, ctx, w, false);
                w.close_block();
            }
            w.close_block();
        }
        Region::TryCatch { body, catches } => {
            w.write("try");
            w.open_block();
            emit_kt_region(body, blocks, ctx, w, false);
            for (catch_ty, reg) in catches {
                w.dedent();
                let ty_name = catch_ty
                    .as_deref()
                    .map(|t| t.rsplit('.').next().unwrap_or(t))
                    .unwrap_or("Throwable");
                let _ = write!(w, "}} catch (e: {ty_name})");
                w.open_block();
                emit_kt_region(reg, blocks, ctx, w, false);
            }
            w.close_block();
        }
    }
}

fn single_phi_copy_block<'a>(
    region: &Region,
    blocks: &[BasicBlock],
    ctx: &'a KtEmitCtx<'_>,
) -> Option<&'a (Reg, Operand)> {
    let bid = match region {
        Region::Block(id) => *id,
        Region::Seq(items) if items.len() == 1 => match items[0] {
            Region::Block(id) => id,
            _ => return None,
        },
        _ => return None,
    };
    let has_insns = blocks.get(bid.0 as usize).is_some_and(|blk| {
        blk.insns.iter().any(|i| {
            !matches!(i.op, Op::Nop | Op::Phi | Op::Jump | Op::Branch)
                && !is_kotlin_intrinsics_noise(i)
                && !is_coroutine_noise(i)
                && !(ctx.is_composable && is_compose_boilerplate(i))
        })
    });
    if has_insns {
        return None;
    }
    let copies = ctx.phi_copies.get(&bid.0)?;
    if copies.len() == 1 {
        Some(&copies[0])
    } else {
        None
    }
}

fn collect_ternary_phi_dsts(
    region: &Region,
    blocks: &[BasicBlock],
    ctx: &KtEmitCtx<'_>,
    copy_counts: &HashMap<(u16, Option<u32>), usize>,
    out: &mut HashSet<(u16, Option<u32>)>,
) {
    match region {
        Region::Seq(items) => {
            for item in items {
                collect_ternary_phi_dsts(item, blocks, ctx, copy_counts, out);
            }
        }
        Region::If {
            then_region,
            else_region,
            ..
        } => {
            if let Some(else_reg) = else_region
                && let Some((dst, _, _)) = try_extract_ternary(then_region, else_reg, blocks, ctx)
            {
                let key = (dst.index, dst.version);
                if copy_counts.get(&key).copied().unwrap_or(0) <= 2 {
                    out.insert(key);
                }
            }
            collect_ternary_phi_dsts(then_region, blocks, ctx, copy_counts, out);
            if let Some(else_reg) = else_region {
                collect_ternary_phi_dsts(else_reg, blocks, ctx, copy_counts, out);
            }
        }
        Region::Loop { body, .. } | Region::DoWhile { body, .. } => {
            collect_ternary_phi_dsts(body, blocks, ctx, copy_counts, out);
        }
        Region::Switch { cases, default, .. } => {
            for (_, body) in cases {
                collect_ternary_phi_dsts(body, blocks, ctx, copy_counts, out);
            }
            if let Some(def) = default {
                collect_ternary_phi_dsts(def, blocks, ctx, copy_counts, out);
            }
        }
        Region::TryCatch { body, catches } => {
            collect_ternary_phi_dsts(body, blocks, ctx, copy_counts, out);
            for (_, catch_body) in catches {
                collect_ternary_phi_dsts(catch_body, blocks, ctx, copy_counts, out);
            }
        }
        Region::Block(_) | Region::Break | Region::Continue => {}
    }
}

fn try_extract_ternary(
    then_reg: &Region,
    else_reg: &Region,
    blocks: &[BasicBlock],
    ctx: &KtEmitCtx<'_>,
) -> Option<(Reg, Operand, Operand)> {
    let (d1, v1) = single_phi_copy_block(then_reg, blocks, ctx)?;
    let (d2, v2) = single_phi_copy_block(else_reg, blocks, ctx)?;
    if d1.index == d2.index && d1.version == d2.version {
        Some((d1.clone(), v1.clone(), v2.clone()))
    } else {
        None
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

fn region_ends_with_exit(region: &Region, blocks: &[BasicBlock]) -> bool {
    match region {
        Region::Seq(items) => items
            .last()
            .is_some_and(|last| region_ends_with_exit(last, blocks)),
        Region::Block(id) => blocks.get(id.0 as usize).is_some_and(|blk| {
            blk.insns
                .last()
                .is_some_and(|i| matches!(i.op, Op::Return | Op::Throw))
        }),
        _ => false,
    }
}

fn unwrap_single_if<'a>(
    region: &'a Region,
    blocks: &[BasicBlock],
    ctx: &KtEmitCtx<'_>,
) -> Option<&'a Region> {
    let candidate = match region {
        Region::If { .. } => region,
        Region::Seq(items) if items.len() == 1 => &items[0],
        _ => return None,
    };
    if let Region::If { cond_block, .. } = candidate {
        let has_extra = blocks.get(cond_block.0 as usize).is_some_and(|blk| {
            blk.insns
                .iter()
                .any(|i| !matches!(i.op, Op::Nop | Op::Phi | Op::Jump | Op::Branch))
                && !blk.insns.iter().all(is_kotlin_intrinsics_noise)
        });
        let has_phi = ctx
            .phi_copies
            .get(&cond_block.0)
            .is_some_and(|v| !v.is_empty());
        if !has_extra && !has_phi {
            return Some(candidate);
        }
    }
    None
}

fn is_empty_static_init(method: &MethodDef) -> bool {
    method.blocks.iter().all(|blk| {
        blk.insns.iter().all(|i| {
            matches!(i.op, Op::Nop | Op::Phi | Op::Jump | Op::Branch)
                || (i.op == Op::Return && i.operands.is_empty())
        })
    })
}

fn is_compose_changed_cond(op: &Operand, ctx: &KtEmitCtx<'_>) -> bool {
    match op {
        Operand::Reg(r) => {
            r.version == Some(0)
                && ctx
                    .param_names
                    .get(&r.index)
                    .is_some_and(|n| n == "$changed")
        }
        Operand::Expr(inner) => inner
            .operands
            .iter()
            .any(|arg| is_compose_changed_cond(arg, ctx)),
        _ => false,
    }
}

fn is_compose_skip_region(region: &Region, blocks: &[BasicBlock]) -> bool {
    match region {
        Region::Seq(items) => items.iter().any(|r| is_compose_skip_region(r, blocks)),
        Region::If {
            then_region,
            else_region,
            ..
        } => {
            is_compose_skip_region(then_region, blocks)
                || else_region
                    .as_ref()
                    .is_some_and(|r| is_compose_skip_region(r, blocks))
        }
        Region::Block(id) => blocks.get(id.0 as usize).is_some_and(|blk| {
            blk.insns.iter().any(|i| {
                matches!(
                    &i.payload,
                    OpPayload::Call { target, .. }
                        if target.contains("Composer.skipToGroupEnd(")
                            || target.contains("Composer.getSkipping(")
                )
            })
        }),
        _ => false,
    }
}

fn is_region_empty(region: &Region, blocks: &[BasicBlock], ctx: &KtEmitCtx<'_>) -> bool {
    match region {
        Region::Seq(items) => items.iter().all(|item| is_region_empty(item, blocks, ctx)),
        Region::Block(id) => {
            let has_insns = blocks.get(id.0 as usize).is_some_and(|blk| {
                blk.insns.iter().any(|i| {
                    !matches!(i.op, Op::Nop | Op::Phi | Op::Jump | Op::Branch)
                        && !is_kotlin_intrinsics_noise(i)
                        && !is_coroutine_noise(i)
                        && !(ctx.is_composable && is_compose_boilerplate(i))
                })
            });
            let has_phi_copies = ctx.phi_copies.get(&id.0).is_some_and(|v| !v.is_empty());
            !has_insns && !has_phi_copies
        }
        _ => false,
    }
}

fn emit_kt_block_insns(
    block: &BasicBlock,
    skip_last_branch: bool,
    is_tail_block: bool,
    ctx: &mut KtEmitCtx<'_>,
    w: &mut SourceWriter,
) {
    let len = block.insns.len();
    for (i, insn) in block.insns.iter().enumerate() {
        if skip_last_branch && i + 1 == len && (insn.op == Op::Branch || insn.op == Op::Switch) {
            continue;
        }
        if is_tail_block
            && i + 1 == len
            && insn.op == Op::Return
            && (ctx.in_constructor || ctx.return_type == ValueType::VOID)
            && insn.operands.is_empty()
        {
            continue;
        }
        if is_kotlin_intrinsics_noise(insn) || is_coroutine_noise(insn) {
            continue;
        }
        if ctx.is_composable && is_compose_boilerplate(insn) {
            continue;
        }
        write_kt_insn(w, insn, ctx);
    }
    if let Some(copies) = ctx.phi_copies.get(&block.id.0) {
        for (dst, src) in copies {
            write_reg(w, dst, ctx);
            w.write(" = ");
            write_typed_operand(w, src, &dst.ty, ctx);
            w.newline();
        }
    }
}

fn write_assign_lhs(w: &mut SourceWriter, insn: &Instruction, ctx: &mut KtEmitCtx<'_>) {
    let Some(r) = &insn.dst else {
        return;
    };
    let is_param = r.version == Some(0) && ctx.param_names.contains_key(&r.index);
    if !is_param && ctx.declared.insert((r.index, r.version)) {
        w.write("val ");
    }
    write_reg(w, r, ctx);
    w.write(" = ");
}

fn write_kt_insn(w: &mut SourceWriter, insn: &Instruction, ctx: &mut KtEmitCtx<'_>) {
    match insn.op {
        Op::Nop | Op::Phi | Op::Jump | Op::Branch | Op::Switch => return,
        Op::Return => match insn.operands.first() {
            Some(op) => {
                w.write("return ");
                let ret_ty = ctx.return_type.clone();
                write_typed_operand(w, op, &ret_ty, ctx);
            }
            None => {
                w.write("return");
            }
        },
        Op::Throw => {
            w.write("throw ");
            if let Some(op) = insn.operands.first() {
                write_operand(w, op, ctx);
            }
        }
        Op::Const | Op::Copy | Op::ConstStr => {
            write_assign_lhs(w, insn, ctx);
            if let Some(op) = insn.operands.first() {
                let dst_ty = insn.dst.as_ref().map(|r| &r.ty).unwrap_or(&ValueType::VOID);
                write_typed_operand(w, op, dst_ty, ctx);
            }
        }
        Op::ConstClass => {
            write_assign_lhs(w, insn, ctx);
            if let Some(op) = insn.operands.first() {
                write_operand(w, op, ctx);
            }
            w.write("::class.java");
        }
        Op::NewObject => {
            write_assign_lhs(w, insn, ctx);
            if let Some(op) = insn.operands.first() {
                write_operand(w, op, ctx);
            }
            w.write("()");
        }
        Op::Construct => {
            write_assign_lhs(w, insn, ctx);
            write_construct_expr(w, insn, ctx);
        }
        Op::NewArray => {
            write_assign_lhs(w, insn, ctx);
            w.write("arrayOfNulls<");
            if let Some(op) = insn.operands.get(1) {
                write_operand(w, op, ctx);
            }
            w.write(">(");
            if let Some(op) = insn.operands.first() {
                write_operand(w, op, ctx);
            }
            w.write(")");
        }
        Op::FilledArray => {
            write_assign_lhs(w, insn, ctx);
            w.write("arrayOf(");
            for (i, elem) in insn.operands.iter().skip(1).enumerate() {
                if i > 0 {
                    w.write(", ");
                }
                write_operand(w, elem, ctx);
            }
            w.write(")");
        }
        Op::ArrayLen => {
            write_assign_lhs(w, insn, ctx);
            if let Some(op) = insn.operands.first() {
                write_operand(w, op, ctx);
            }
            w.write(".size");
        }
        Op::ArrayLoad => {
            write_assign_lhs(w, insn, ctx);
            if let Some(op) = insn.operands.first() {
                write_operand(w, op, ctx);
            }
            w.write("[");
            if let Some(op) = insn.operands.get(1) {
                write_operand(w, op, ctx);
            }
            w.write("]");
        }
        Op::ArrayStore => {
            if let Some(op) = insn.operands.first() {
                write_operand(w, op, ctx);
            }
            w.write("[");
            if let Some(op) = insn.operands.get(1) {
                write_operand(w, op, ctx);
            }
            w.write("] = ");
            if let Some(op) = insn.operands.get(2) {
                write_operand(w, op, ctx);
            }
        }
        Op::CheckCast | Op::Cast => {
            write_assign_lhs(w, insn, ctx);
            if insn.op == Op::CheckCast
                && let Some(op) = insn.operands.first()
                && is_this_operand(op, ctx)
            {
                w.write("this");
            } else {
                if let Some(op) = insn.operands.first() {
                    write_operand(w, op, ctx);
                }
                w.write(" as ");
                if insn.op == Op::CheckCast {
                    if let Some(op) = insn.operands.get(1) {
                        write_operand(w, op, ctx);
                    }
                } else if let Some(r) = &insn.dst {
                    write_kt_type(w, &r.ty);
                } else {
                    w.write("Any");
                }
            }
        }
        Op::InstanceOf => {
            write_assign_lhs(w, insn, ctx);
            if let Some(op) = insn.operands.first() {
                write_operand(w, op, ctx);
            }
            w.write(" is ");
            if let Some(op) = insn.operands.get(1) {
                write_operand(w, op, ctx);
            }
        }
        Op::Neg => {
            write_assign_lhs(w, insn, ctx);
            w.write("-");
            if let Some(op) = insn.operands.first() {
                write_operand(w, op, ctx);
            }
        }
        Op::Not => {
            write_assign_lhs(w, insn, ctx);
            if let Some(op) = insn.operands.first() {
                write_operand(w, op, ctx);
            }
            w.write(".inv()");
        }
        Op::Binary => {
            if let Some(dst) = &insn.dst
                && let Some(Operand::Reg(r)) = insn.operands.first()
                && r.index == dst.index
                && r.version == dst.version
                && let Some(rhs) = insn.operands.get(1)
                && const_int_value(rhs) == Some(1)
            {
                match insn.payload {
                    OpPayload::Binary(BinaryOp::Add) => {
                        write_reg(w, dst, ctx);
                        w.write("++");
                        w.newline();
                        return;
                    }
                    OpPayload::Binary(BinaryOp::Sub) => {
                        write_reg(w, dst, ctx);
                        w.write("--");
                        w.newline();
                        return;
                    }
                    _ => {}
                }
            }
            let op_str = match insn.payload {
                OpPayload::Binary(b) => fmt_binary(b),
                _ => "?",
            };
            write_assign_lhs(w, insn, ctx);
            if let Some(op) = insn.operands.first() {
                write_operand(w, op, ctx);
            }
            let _ = write!(w, " {op_str} ");
            if let Some(op) = insn.operands.get(1) {
                write_operand(w, op, ctx);
            }
        }
        Op::FieldLoad => {
            let target = match &insn.payload {
                OpPayload::Field { target } => target.as_str(),
                _ => "?",
            };
            write_assign_lhs(w, insn, ctx);
            if let Some(op) = insn.operands.first() {
                write_operand(w, op, ctx);
            }
            let _ = write!(w, ".{target}");
        }
        Op::FieldStore => {
            let target = match &insn.payload {
                OpPayload::Field { target } => target.as_str(),
                _ => "?",
            };
            if let Some(op) = insn.operands.get(1) {
                write_operand(w, op, ctx);
            }
            let _ = write!(w, ".{target} = ");
            if let Some(op) = insn.operands.first() {
                write_operand(w, op, ctx);
            }
        }
        Op::StaticLoad => {
            let target = match &insn.payload {
                OpPayload::Field { target } => target.as_str(),
                _ => "?",
            };
            write_assign_lhs(w, insn, ctx);
            w.write(target);
        }
        Op::StaticStore => {
            let target = match &insn.payload {
                OpPayload::Field { target } => target.as_str(),
                _ => "?",
            };
            let _ = write!(w, "{target} = ");
            if let Some(op) = insn.operands.first() {
                write_operand(w, op, ctx);
            }
        }
        Op::Call => {
            if insn.dst.is_some() {
                write_assign_lhs(w, insn, ctx);
            }
            write_call_expr(w, insn, ctx);
        }
        Op::CallResult => {
            write_assign_lhs(w, insn, ctx);
            w.write("<result>");
        }
        Op::CatchException => {
            write_assign_lhs(w, insn, ctx);
            w.write("<exception>");
        }
        Op::MonitorEnter => {
            w.write("synchronized(");
            if let Some(op) = insn.operands.first() {
                write_operand(w, op, ctx);
            }
            w.write(")");
            w.open_block();
            return;
        }
        Op::MonitorExit => {
            w.close_block();
            return;
        }
    }
    w.newline();
}

fn write_cond_expr(
    w: &mut SourceWriter,
    cond: Cond,
    lhs: &Operand,
    rhs: &Operand,
    ctx: &KtEmitCtx<'_>,
) {
    let lhs_ty = match lhs {
        Operand::Reg(r) => Some(&r.ty),
        Operand::Expr(inner) => inner.dst.as_ref().map(|r| &r.ty),
        _ => None,
    };
    write_operand(w, lhs, ctx);
    let _ = write!(w, " {} ", fmt_cond(cond));
    if let Some(ty) = lhs_ty
        && (*ty == ValueType::BOOL || ty.is_object() || matches!(ty, ValueType::Array(_)))
    {
        write_typed_operand(w, rhs, ty, ctx);
    } else {
        write_operand(w, rhs, ctx);
    }
}

fn write_reg(w: &mut SourceWriter, r: &Reg, ctx: &KtEmitCtx<'_>) {
    if r.version == Some(0)
        && let Some(name) = ctx.param_names.get(&r.index)
    {
        w.write(name);
        return;
    }
    if let Some(name) = ctx.local_names.get(&(r.index, r.version)) {
        w.write(name);
        return;
    }
    match r.version {
        Some(v) => {
            let _ = write!(w, "v{}_{v}", r.index);
        }
        None => {
            let _ = write!(w, "v{}", r.index);
        }
    }
}

fn const_int_value(op: &Operand) -> Option<i64> {
    match op {
        Operand::Int(v) => Some(*v),
        Operand::Expr(inner) if inner.op == Op::Const => {
            if let Some(Operand::Int(v)) = inner.operands.first() {
                Some(*v)
            } else {
                None
            }
        }
        _ => None,
    }
}

fn is_zero_arg(op: &Operand, ctx: &KtEmitCtx<'_>) -> bool {
    match op {
        Operand::Int(0) => true,
        Operand::Expr(_) => const_int_value(op) == Some(0),
        Operand::Reg(r) => ctx.zero_regs.contains(&(r.index, r.version)),
        _ => false,
    }
}

fn write_typed_operand(
    w: &mut SourceWriter,
    op: &Operand,
    expected_ty: &ValueType,
    ctx: &KtEmitCtx<'_>,
) {
    if *expected_ty == ValueType::BOOL
        && let Some(v) = const_int_value(op)
    {
        w.write(if v == 0 { "false" } else { "true" });
        return;
    }
    if *expected_ty == ValueType::FLOAT
        && let Some(v) = const_int_value(op)
    {
        let f = f32::from_bits(v as u32);
        if f.is_nan() {
            w.write("Float.NaN");
        } else if f.is_infinite() {
            w.write(if f.is_sign_positive() {
                "Float.POSITIVE_INFINITY"
            } else {
                "Float.NEGATIVE_INFINITY"
            });
        } else {
            let _ = write!(w, "{f:?}f");
        }
        return;
    }
    if *expected_ty == ValueType::DOUBLE
        && let Some(v) = const_int_value(op)
    {
        let d = f64::from_bits(v as u64);
        if d.is_nan() {
            w.write("Double.NaN");
        } else if d.is_infinite() {
            w.write(if d.is_sign_positive() {
                "Double.POSITIVE_INFINITY"
            } else {
                "Double.NEGATIVE_INFINITY"
            });
        } else {
            let _ = write!(w, "{d:?}");
        }
        return;
    }
    if (expected_ty.is_object() || matches!(expected_ty, ValueType::Array(_)))
        && const_int_value(op) == Some(0)
    {
        w.write("null");
        return;
    }
    write_operand(w, op, ctx);
}

fn write_operand(w: &mut SourceWriter, op: &Operand, ctx: &KtEmitCtx<'_>) {
    match op {
        Operand::Reg(r) => write_reg(w, r, ctx),
        Operand::Int(v) => {
            if let Ok(id) = u32::try_from(*v)
                && (0x7f00_0000..=0x7fff_ffff).contains(&id)
                && let Some(r_name) = ctx.resources.get(&id)
            {
                w.write(r_name);
                return;
            }
            let _ = write!(w, "{v}");
        }
        Operand::Str(s) => {
            let _ = write!(w, "{s:?}");
        }
        Operand::Type(t) => write_kt_type(w, t),
        Operand::Expr(inner) => write_expr(w, inner, ctx),
    }
}

fn write_expr(w: &mut SourceWriter, insn: &Instruction, ctx: &KtEmitCtx<'_>) {
    match insn.op {
        Op::Const | Op::Copy | Op::ConstStr => {
            if let Some(op) = insn.operands.first() {
                write_operand(w, op, ctx);
            }
        }
        Op::ConstClass => {
            if let Some(op) = insn.operands.first() {
                write_operand(w, op, ctx);
            }
            w.write("::class.java");
        }
        Op::Construct => write_construct_expr(w, insn, ctx),
        Op::Binary => {
            if let Some(dst) = &insn.dst
                && let Some(Operand::Reg(r)) = insn.operands.first()
                && r.index == dst.index
                && r.version == dst.version
                && let Some(rhs) = insn.operands.get(1)
                && const_int_value(rhs) == Some(1)
            {
                match insn.payload {
                    OpPayload::Binary(BinaryOp::Add) => {
                        write_reg(w, dst, ctx);
                        w.write("++");
                        w.newline();
                        return;
                    }
                    OpPayload::Binary(BinaryOp::Sub) => {
                        write_reg(w, dst, ctx);
                        w.write("--");
                        w.newline();
                        return;
                    }
                    _ => {}
                }
            }
            let op_str = match insn.payload {
                OpPayload::Binary(b) => fmt_binary(b),
                _ => "?",
            };
            w.write("(");
            if let Some(op) = insn.operands.first() {
                write_operand(w, op, ctx);
            }
            let _ = write!(w, " {op_str} ");
            if let Some(op) = insn.operands.get(1) {
                write_operand(w, op, ctx);
            }
            w.write(")");
        }
        Op::Neg => {
            w.write("-");
            if let Some(op) = insn.operands.first() {
                write_operand(w, op, ctx);
            }
        }
        Op::Not => {
            if let Some(op) = insn.operands.first() {
                write_operand(w, op, ctx);
            }
            w.write(".inv()");
        }
        Op::Cast | Op::CheckCast => {
            w.write("(");
            if let Some(op) = insn.operands.first() {
                write_operand(w, op, ctx);
            }
            w.write(" as ");
            if insn.op == Op::CheckCast {
                if let Some(op) = insn.operands.get(1) {
                    write_operand(w, op, ctx);
                }
            } else if let Some(r) = &insn.dst {
                write_kt_type(w, &r.ty);
            } else {
                w.write("Any");
            }
            w.write(")");
        }
        Op::InstanceOf => {
            w.write("(");
            if let Some(op) = insn.operands.first() {
                write_operand(w, op, ctx);
            }
            w.write(" is ");
            if let Some(op) = insn.operands.get(1) {
                write_operand(w, op, ctx);
            }
            w.write(")");
        }
        Op::ArrayLen => {
            if let Some(op) = insn.operands.first() {
                write_operand(w, op, ctx);
            }
            w.write(".size");
        }
        Op::ArrayLoad => {
            if let Some(op) = insn.operands.first() {
                write_operand(w, op, ctx);
            }
            w.write("[");
            if let Some(op) = insn.operands.get(1) {
                write_operand(w, op, ctx);
            }
            w.write("]");
        }
        Op::FieldLoad => {
            let target = match &insn.payload {
                OpPayload::Field { target } => target.as_str(),
                _ => "?",
            };
            if let Some(op) = insn.operands.first() {
                write_operand(w, op, ctx);
            }
            let _ = write!(w, ".{target}");
        }
        Op::StaticLoad => match &insn.payload {
            OpPayload::Field { target } => {
                w.write(target);
            }
            _ => {
                w.write("?");
            }
        },
        Op::Call => write_call_expr(w, insn, ctx),
        _ => {
            let _ = write!(w, "<{:?}>", insn.op);
        }
    }
}

fn is_this_operand(op: &Operand, ctx: &KtEmitCtx<'_>) -> bool {
    matches!(
        op,
        Operand::Reg(r)
            if r.version == Some(0)
                && ctx.param_names.get(&r.index).map(String::as_str) == Some("this")
    )
}

fn is_composer_operand(op: &Operand, ctx: &KtEmitCtx<'_>) -> bool {
    matches!(
        op,
        Operand::Reg(r)
            if r.version == Some(0)
                && ctx.param_names.get(&r.index).map(String::as_str) == Some("$composer")
    )
}

fn trim_compose_args<'a>(args: &'a [Operand], ctx: &KtEmitCtx<'_>) -> &'a [Operand] {
    if !ctx.is_composable {
        return args;
    }
    if args.len() >= 3
        && is_composer_operand(&args[args.len() - 3], ctx)
        && const_int_value(&args[args.len() - 2]).is_some()
        && const_int_value(&args[args.len() - 1]).is_some()
    {
        return &args[..args.len() - 3];
    }
    if args.len() >= 2
        && is_composer_operand(&args[args.len() - 2], ctx)
        && const_int_value(&args[args.len() - 1]).is_some()
    {
        return &args[..args.len() - 2];
    }
    args
}

fn write_arg_list(
    w: &mut SourceWriter,
    args: &[Operand],
    param_types: &[ValueType],
    ctx: &KtEmitCtx<'_>,
) {
    let args = trim_compose_args(args, ctx);
    w.write("(");
    for (i, arg) in args.iter().enumerate() {
        if i > 0 {
            w.write(", ");
        }
        if let Some(ty) = param_types.get(i) {
            write_typed_operand(w, arg, ty, ctx);
        } else {
            write_operand(w, arg, ctx);
        }
    }
    w.write(")");
}

fn write_construct_expr(w: &mut SourceWriter, insn: &Instruction, ctx: &KtEmitCtx<'_>) {
    let (target, param_types) = match &insn.payload {
        OpPayload::Call {
            target,
            param_types,
            ..
        } => (target.as_str(), param_types.as_slice()),
        _ => ("Any", &[][..]),
    };
    let head = target.split('(').next().unwrap_or(target);
    let owner = head.rsplit_once('.').map(|(o, _)| o).unwrap_or(head);
    let short_owner = owner.rsplit('.').next().unwrap_or(owner);
    w.write(short_owner);
    write_arg_list(w, &insn.operands, param_types, ctx);
}

fn write_call_expr(w: &mut SourceWriter, insn: &Instruction, ctx: &KtEmitCtx<'_>) {
    let (target, kind, param_types) = match &insn.payload {
        OpPayload::Call {
            target,
            kind,
            param_types,
            ..
        } => (target.as_str(), *kind, param_types.as_slice()),
        _ => ("call", CallKind::Static, &[][..]),
    };

    let head = target.split('(').next().unwrap_or(target);
    let (owner, method_name) = head.rsplit_once('.').unwrap_or(("", head));
    let short_owner = owner.rsplit('.').next().unwrap_or(owner);

    if method_name == "<init>" {
        let is_this_recv = matches!(
            insn.operands.first(),
            Some(Operand::Reg(r)) if r.version == Some(0) && ctx.param_names.get(&r.index).map(String::as_str) == Some("this")
        );
        let args = insn.operands.get(1..).unwrap_or(&[]);
        if ctx.in_constructor && is_this_recv {
            if owner == ctx.class_name {
                w.write("this");
            } else {
                w.write("super");
            }
        } else {
            w.write(short_owner);
        }
        write_arg_list(w, args, param_types, ctx);
        return;
    }

    if head == "java.lang.StringBuilder.toString"
        && let Some(Operand::Expr(recv)) = insn.operands.first()
    {
        let mut parts = Vec::new();
        if collect_string_builder_parts(recv, &mut parts) && !parts.is_empty() {
            parts.reverse();
            for (i, part) in parts.iter().enumerate() {
                if i > 0 {
                    w.write(" + ");
                }
                write_operand(w, part, ctx);
            }
            return;
        }
    }

    if let Some(stripped_name) = method_name.strip_suffix("$default") {
        let call_args = if kind == CallKind::Static || insn.operands.is_empty() {
            &insn.operands[..]
        } else {
            &insn.operands[1..]
        };
        if call_args.len() >= 3
            && let Some(mask) = const_int_value(&call_args[call_args.len() - 2])
        {
            let user_args = &call_args[..call_args.len() - 2];
            let ext_offset = usize::from(
                kind == CallKind::Static
                    && (mask & 1) != 0
                    && user_args.len() >= 2
                    && !is_zero_arg(&user_args[0], ctx),
            );
            if kind == CallKind::Static || insn.operands.is_empty() {
                let _ = write!(w, "{short_owner}.{stripped_name}");
            } else if kind == CallKind::Super {
                let _ = write!(w, "super.{stripped_name}");
            } else {
                write_operand(w, &insn.operands[0], ctx);
                let _ = write!(w, ".{stripped_name}");
            }
            w.write("(");
            let mut first = true;
            for (idx, arg) in user_args.iter().enumerate() {
                if idx >= ext_offset
                    && ((mask >> (idx - ext_offset)) & 1) != 0
                    && is_zero_arg(arg, ctx)
                {
                    continue;
                }
                if !first {
                    w.write(", ");
                }
                if let Some(ty) = param_types.get(idx) {
                    write_typed_operand(w, arg, ty, ctx);
                } else {
                    write_operand(w, arg, ctx);
                }
                first = false;
            }
            w.write(")");
            return;
        }
    }

    if kind == CallKind::Static || insn.operands.is_empty() {
        let _ = write!(w, "{short_owner}.{method_name}");
        write_arg_list(w, &insn.operands, param_types, ctx);
        return;
    }

    let args = &insn.operands[1..];
    if kind == CallKind::Super {
        let _ = write!(w, "super.{method_name}");
    } else if is_this_operand(&insn.operands[0], ctx) {
        w.write(method_name);
    } else {
        write_operand(w, &insn.operands[0], ctx);
        let _ = write!(w, ".{method_name}");
    }
    write_arg_list(w, args, param_types, ctx);
}

fn collect_string_builder_parts<'a>(
    mut cur: &'a Instruction,
    parts: &mut Vec<&'a Operand>,
) -> bool {
    loop {
        match cur.op {
            Op::Construct => {
                if let OpPayload::Call { target, .. } = &cur.payload
                    && target.starts_with("java.lang.StringBuilder.<init>(")
                {
                    if let Some(arg) = cur.operands.first() {
                        parts.push(arg);
                    }
                    return true;
                }
                return false;
            }
            Op::Call => {
                if let OpPayload::Call { target, .. } = &cur.payload
                    && target.starts_with("java.lang.StringBuilder.append(")
                    && let Some(arg) = cur.operands.get(1)
                {
                    parts.push(arg);
                    if let Some(Operand::Expr(prev)) = cur.operands.first() {
                        cur = prev;
                        continue;
                    }
                }
                return false;
            }
            _ => return false,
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
                if !is_kotlin_intrinsics_noise(insn) {
                    collect_insn_imports(insn, pkg, &mut imports);
                }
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
        _ => {}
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
    if pkg == "java.lang"
        || pkg == current_pkg
        || fqcn == "kotlin.jvm.internal.Intrinsics"
        || fqcn == "androidx.compose.runtime.ComposerKt"
    {
        return;
    }
    imports.insert(fqcn.replace('$', "."));
}

fn write_const_value(w: &mut SourceWriter, cv: &ConstValue) {
    match cv {
        ConstValue::Int(v) => {
            let _ = write!(w, "{v}");
        }
        ConstValue::Float(v) => {
            let _ = write!(w, "{v}");
        }
        ConstValue::String(s) => {
            let _ = write!(w, "{s:?}");
        }
        ConstValue::Bool(b) => {
            w.write(if *b { "true" } else { "false" });
        }
        ConstValue::Null => {
            w.write("null");
        }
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
        BinaryOp::Shl => "shl",
        BinaryOp::Shr => "shr",
        BinaryOp::UShr => "ushr",
        BinaryOp::And => "and",
        BinaryOp::Or => "or",
        BinaryOp::Xor => "xor",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{BlockId, ClassId, MethodId, Modifiers};

    #[test]
    fn emits_kotlin_and_compose_with_recovered_param_names() {
        let mut cls = ClassDef::new(
            ClassId(0),
            "com.example.GreetingScreen".into(),
            Modifiers::PUBLIC,
        );
        cls.source_file = Some("GreetingScreen.kt".into());
        cls.super_class = Some("java.lang.Object".into());

        let mut m = MethodDef::new(
            MethodId(0),
            "Greeting".into(),
            Modifiers::PUBLIC | Modifiers::STATIC,
        );
        m.return_type = ValueType::VOID;
        m.param_types = vec![
            ValueType::object("java.lang.String"),
            ValueType::object("androidx.compose.runtime.Composer"),
            ValueType::INT,
        ];
        m.reg_count = 3;
        m.in_regs = 3;

        let mut check = Instruction::new(Op::Call, 0);
        check.payload = OpPayload::Call {
            target: "kotlin.jvm.internal.Intrinsics.checkNotNullParameter(java.lang.Object, java.lang.String): void".into(),
            kind: CallKind::Static,
            ret_type: ValueType::VOID,
            param_types: Vec::new(),
        };
        check.operands.push(Operand::Reg(Reg {
            index: 0,
            version: Some(0),
            ty: ValueType::object("java.lang.String"),
        }));
        check.operands.push(Operand::Str("title".into()));

        let mut start_grp = Instruction::new(Op::Call, 1);
        start_grp.payload = OpPayload::Call {
            target: "androidx.compose.runtime.Composer.startRestartGroup(int): androidx.compose.runtime.Composer".into(),
            kind: CallKind::Interface,
            ret_type: ValueType::object("androidx.compose.runtime.Composer"),
            param_types: Vec::new(),
        };
        start_grp.operands.push(Operand::Reg(Reg {
            index: 1,
            version: Some(0),
            ty: ValueType::object("androidx.compose.runtime.Composer"),
        }));
        start_grp.operands.push(Operand::Int(123));

        let mut text_call = Instruction::new(Op::Call, 2);
        text_call.payload = OpPayload::Call {
            target: "androidx.compose.material3.TextKt.Text(java.lang.String): void".into(),
            kind: CallKind::Static,
            ret_type: ValueType::VOID,
            param_types: Vec::new(),
        };
        text_call.operands.push(Operand::Reg(Reg {
            index: 0,
            version: Some(0),
            ty: ValueType::object("java.lang.String"),
        }));

        let ret = Instruction::new(Op::Return, 3);

        let mut blk = BasicBlock::new(BlockId(0), 0);
        blk.insns = vec![check, start_grp, text_call, ret];
        m.blocks.push(blk);
        cls.methods.push(m);

        assert!(is_kotlin_class(&cls));
        let kt = emit_kotlin_class(&cls);
        assert!(kt.contains("package com.example"));
        assert!(kt.contains("@Composable"));
        assert!(kt.contains("fun Greeting(title: String)"));
        assert!(kt.contains("TextKt.Text(title)"));
        assert!(!kt.contains("checkNotNullParameter"));
        assert!(!kt.contains("startRestartGroup"));
    }

    #[test]
    fn emits_launch_default_without_dropping_receiver() {
        let mut cls = ClassDef::new(ClassId(0), "com.example.App".into(), Modifiers::PUBLIC);
        cls.source_file = Some("App.kt".into());
        cls.super_class = Some("java.lang.Object".into());

        let mut m = MethodDef::new(
            MethodId(0),
            "start".into(),
            Modifiers::PUBLIC | Modifiers::STATIC,
        );
        m.return_type = ValueType::VOID;
        m.param_types = vec![
            ValueType::object("kotlinx.coroutines.CoroutineScope"),
            ValueType::object("kotlin.jvm.functions.Function2"),
        ];
        m.reg_count = 6;
        m.in_regs = 2;

        // Separate registers holding null/0 constants (as in real DEX register allocation).
        let mut c_null1 = Instruction::new(Op::Const, 0);
        c_null1.dst = Some(Reg {
            index: 0,
            version: Some(0),
            ty: ValueType::object("java.lang.Object"),
        });
        c_null1.operands.push(Operand::Int(0));

        let mut c_null2 = Instruction::new(Op::Const, 1);
        c_null2.dst = Some(Reg {
            index: 1,
            version: Some(0),
            ty: ValueType::object("java.lang.Object"),
        });
        c_null2.operands.push(Operand::Int(0));

        let mut c_marker = Instruction::new(Op::Const, 2);
        c_marker.dst = Some(Reg {
            index: 2,
            version: Some(0),
            ty: ValueType::object("java.lang.Object"),
        });
        c_marker.operands.push(Operand::Int(0));

        let mut call = Instruction::new(Op::Call, 3);
        call.payload = OpPayload::Call {
            target: "kotlinx.coroutines.BuildersKt.launch$default(kotlinx.coroutines.CoroutineScope, kotlin.coroutines.CoroutineContext, kotlinx.coroutines.CoroutineStart, kotlin.jvm.functions.Function2, int, java.lang.Object): kotlinx.coroutines.Job".into(),
            kind: CallKind::Static,
            ret_type: ValueType::object("kotlinx.coroutines.Job"),
            param_types: vec![
                ValueType::object("kotlinx.coroutines.CoroutineScope"),
                ValueType::object("kotlin.coroutines.CoroutineContext"),
                ValueType::object("kotlinx.coroutines.CoroutineStart"),
                ValueType::object("kotlin.jvm.functions.Function2"),
                ValueType::INT,
                ValueType::object("java.lang.Object"),
            ],
        };
        call.operands = vec![
            Operand::Reg(Reg {
                index: 4,
                version: Some(0),
                ty: ValueType::object("kotlinx.coroutines.CoroutineScope"),
            }),
            Operand::Reg(Reg {
                index: 0,
                version: Some(0),
                ty: ValueType::object("java.lang.Object"),
            }),
            Operand::Reg(Reg {
                index: 1,
                version: Some(0),
                ty: ValueType::object("java.lang.Object"),
            }),
            Operand::Reg(Reg {
                index: 5,
                version: Some(0),
                ty: ValueType::object("kotlin.jvm.functions.Function2"),
            }),
            Operand::Int(3),
            Operand::Reg(Reg {
                index: 2,
                version: Some(0),
                ty: ValueType::object("java.lang.Object"),
            }),
        ]
        .into();

        let ret = Instruction::new(Op::Return, 4);
        let mut blk = BasicBlock::new(BlockId(0), 0);
        blk.insns = vec![c_null1, c_null2, c_marker, call, ret];
        m.blocks.push(blk);
        cls.methods.push(m);

        let kt = emit_kotlin_class(&cls);
        assert!(
            kt.contains("BuildersKt.launch(p0, p1)"),
            "expected BuildersKt.launch(p0, p1), got:\n{kt}"
        );
    }

    #[test]
    fn emits_companion_default_without_zero_args() {
        let mut cls = ClassDef::new(ClassId(0), "com.example.App".into(), Modifiers::PUBLIC);
        cls.source_file = Some("App.kt".into());
        cls.super_class = Some("java.lang.Object".into());

        let mut m = MethodDef::new(
            MethodId(0),
            "sharing".into(),
            Modifiers::PUBLIC | Modifiers::STATIC,
        );
        m.return_type = ValueType::VOID;
        m.param_types = vec![ValueType::object(
            "kotlinx.coroutines.flow.SharingStarted$Companion",
        )];
        m.reg_count = 3;
        m.in_regs = 1;

        let mut c_zero = Instruction::new(Op::Const, 0);
        c_zero.dst = Some(Reg {
            index: 0,
            version: Some(0),
            ty: ValueType::LONG,
        });
        c_zero.operands.push(Operand::Int(0));

        let mut c_marker = Instruction::new(Op::Const, 1);
        c_marker.dst = Some(Reg {
            index: 1,
            version: Some(0),
            ty: ValueType::object("java.lang.Object"),
        });
        c_marker.operands.push(Operand::Int(0));

        let mut call = Instruction::new(Op::Call, 2);
        call.payload = OpPayload::Call {
            target: "kotlinx.coroutines.flow.SharingStarted$Companion.WhileSubscribed$default(kotlinx.coroutines.flow.SharingStarted$Companion, long, long, int, java.lang.Object): kotlinx.coroutines.flow.SharingStarted".into(),
            kind: CallKind::Virtual,
            ret_type: ValueType::object("kotlinx.coroutines.flow.SharingStarted"),
            param_types: vec![ValueType::LONG, ValueType::LONG, ValueType::INT, ValueType::object("java.lang.Object")],
        };
        call.operands = vec![
            Operand::Reg(Reg {
                index: 2,
                version: Some(0),
                ty: ValueType::object("kotlinx.coroutines.flow.SharingStarted$Companion"),
            }),
            Operand::Reg(Reg {
                index: 0,
                version: Some(0),
                ty: ValueType::LONG,
            }),
            Operand::Reg(Reg {
                index: 0,
                version: Some(0),
                ty: ValueType::LONG,
            }),
            Operand::Int(3),
            Operand::Reg(Reg {
                index: 1,
                version: Some(0),
                ty: ValueType::object("java.lang.Object"),
            }),
        ]
        .into();

        let ret = Instruction::new(Op::Return, 3);
        let mut blk = BasicBlock::new(BlockId(0), 0);
        blk.insns = vec![c_zero, c_marker, call, ret];
        m.blocks.push(blk);
        cls.methods.push(m);

        let kt = emit_kotlin_class(&cls);
        assert!(
            kt.contains("p0.WhileSubscribed()"),
            "expected p0.WhileSubscribed(), got:\n{kt}"
        );
    }

    #[test]
    fn recovers_constructor_param_names_from_field_stores() {
        let mut cls = ClassDef::new(ClassId(0), "com.example.User".into(), Modifiers::PUBLIC);
        cls.source_file = Some("User.kt".into());
        cls.super_class = Some("java.lang.Object".into());

        let mut ctor = MethodDef::new(MethodId(0), "<init>".into(), Modifiers::PUBLIC);
        ctor.return_type = ValueType::VOID;
        ctor.param_types = vec![ValueType::LONG, ValueType::object("java.lang.String")];
        ctor.reg_count = 4;
        ctor.in_regs = 4; // reg 0 = this, reg 1..2 = p0 (id: long), reg 3 = p1 (displayName)

        let mut store_id = Instruction::new(Op::FieldStore, 0);
        store_id.payload = OpPayload::Field {
            target: "com.example.User.id: long".into(),
        };
        store_id.operands = vec![
            Operand::Reg(Reg {
                index: 1,
                version: Some(0),
                ty: ValueType::LONG,
            }),
            Operand::Reg(Reg {
                index: 0,
                version: Some(0),
                ty: ValueType::object("com.example.User"),
            }),
        ]
        .into();

        let mut store_name = Instruction::new(Op::FieldStore, 1);
        store_name.payload = OpPayload::Field {
            target: "com.example.User.displayName: java.lang.String".into(),
        };
        store_name.operands = vec![
            Operand::Reg(Reg {
                index: 3,
                version: Some(0),
                ty: ValueType::object("java.lang.String"),
            }),
            Operand::Reg(Reg {
                index: 0,
                version: Some(0),
                ty: ValueType::object("com.example.User"),
            }),
        ]
        .into();

        let ret = Instruction::new(Op::Return, 2);
        let mut blk = BasicBlock::new(BlockId(0), 0);
        blk.insns = vec![store_id, store_name, ret];
        ctor.blocks.push(blk);
        cls.methods.push(ctor);

        let kt = emit_kotlin_class(&cls);
        assert!(
            kt.contains("constructor(id: Long, displayName: String)"),
            "expected recovered constructor params, got:\n{kt}"
        );
    }
}
