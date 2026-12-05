use crate::codegen::SourceWriter;
use crate::ir::{
    BasicBlock, BinaryOp, CallKind, ClassDef, ClassKind, Cond, ConstValue, Instruction,
    MemberScope, MethodDef, Op, OpPayload, Operand, Reg, Region, ValueType,
};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::fmt::Write as _;

struct EmitCtx<'a> {
    class_name: &'a str,
    in_constructor: bool,
    omit_void_return: bool,
    return_type: ValueType,
    param_names: HashMap<u16, String>,
    local_names: HashMap<(u16, Option<u32>), String>,
    declared: HashSet<(u16, Option<u32>)>,
    phi_copies: HashMap<u32, Vec<(Reg, Operand)>>,
    resources: &'a HashMap<u32, String>,
}

impl<'a> EmitCtx<'a> {
    fn new(
        class_name: &'a str,
        method: &MethodDef,
        resources: &'a HashMap<u32, String>,
    ) -> (Self, Vec<Reg>) {
        let recovered = crate::codegen::kotlin::recover_param_names(method);
        let mut param_names = HashMap::new();
        let mut used_names: HashSet<String> = HashSet::new();
        for (reg_idx, p_idx) in method.param_reg_map() {
            let name = match p_idx {
                None => "this".to_string(),
                Some(i) => method
                    .param_names
                    .get(i)
                    .and_then(|n| n.as_ref())
                    .cloned()
                    .or_else(|| recovered.get(&i).cloned())
                    .unwrap_or_else(|| format!("p{i}")),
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
            if let Some(base) = crate::codegen::kotlin::suggest_java_var_base(&r.ty) {
                let mut candidate = base.clone();
                let mut suffix = 2usize;
                while !used_names.insert(candidate.clone()) {
                    candidate = format!("{base}{suffix}");
                    suffix += 1;
                }
                local_names.insert(key, candidate);
            }
        };
        for blk in &method.blocks {
            for insn in &blk.insns {
                if let Some(dst) = &insn.dst {
                    assign_local(dst);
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

        let is_constructor = method.is_constructor();
        let omit_void_return = is_constructor || method.return_type == ValueType::VOID;
        let ctx = Self {
            class_name,
            in_constructor: is_constructor,
            omit_void_return,
            return_type: method.return_type.clone(),
            param_names,
            local_names,
            declared: seen_decls,
            phi_copies,
            resources,
        };
        (ctx, phi_decls)
    }
}

pub fn emit_class(cls: &ClassDef) -> String {
    let empty = HashMap::new();
    emit_class_with_resources(cls, &empty)
}

pub fn emit_class_with_resources(cls: &ClassDef, resources: &HashMap<u32, String>) -> String {
    let mut w = SourceWriter::new();
    if !cls.package.is_empty() {
        let _ = write!(w, "package {};", cls.package);
        w.newline();
        w.blank_line();
    }

    let imports = collect_imports(cls);
    if !imports.is_empty() {
        for imp in imports {
            let _ = write!(w, "import {imp};");
            w.newline();
        }
        w.blank_line();
    }

    emit_class_body(cls, &mut w, resources);
    w.finish()
}

fn emit_class_body(cls: &ClassDef, w: &mut SourceWriter, resources: &HashMap<u32, String>) {
    let mods = cls.modifiers.format_java(MemberScope::Class);
    let kind_kw = match cls.kind {
        ClassKind::Interface => "interface",
        ClassKind::Enum => "enum",
        ClassKind::Annotation => "@interface",
        ClassKind::Class => "class",
    };

    if !mods.is_empty() {
        let _ = write!(w, "{mods} ");
    }
    let _ = write!(w, "{kind_kw} {}", cls.short_name);

    if let Some(sup) = &cls.super_class
        && sup != "java.lang.Object"
    {
        w.write(" extends ");
        write_short_fqcn(w, sup);
    }
    if !cls.interfaces.is_empty() {
        let kw = if cls.kind == ClassKind::Interface {
            " extends "
        } else {
            " implements "
        };
        w.write(kw);
        for (i, iface) in cls.interfaces.iter().enumerate() {
            if i > 0 {
                w.write(", ");
            }
            write_short_fqcn(w, iface);
        }
    }
    w.open_block();

    for field in &cls.fields {
        let fmods = field.modifiers.format_java(MemberScope::Field);
        if !fmods.is_empty() {
            let _ = write!(w, "{fmods} ");
        }
        let _ = write!(w, "{} {}", field.ty, field.name);
        if let Some(init) = &field.init {
            w.write(" = ");
            write_const_value(w, init);
        }
        w.write(";");
        w.newline();
    }

    if !cls.fields.is_empty() && !cls.methods.is_empty() {
        w.blank_line();
    }

    for (i, method) in cls.methods.iter().enumerate() {
        if i > 0 {
            w.blank_line();
        }
        emit_method_with_resources(&cls.full_name, &cls.short_name, method, w, resources);
    }

    for inner in &cls.nested {
        w.blank_line();
        emit_class_body(inner, w, resources);
    }

    w.close_block();
}

pub fn emit_method(class_name: &str, short_class: &str, method: &MethodDef, w: &mut SourceWriter) {
    let empty = HashMap::new();
    emit_method_with_resources(class_name, short_class, method, w, &empty);
}

fn emit_method_with_resources(
    class_name: &str,
    short_class: &str,
    method: &MethodDef,
    w: &mut SourceWriter,
    resources: &HashMap<u32, String>,
) {
    if method.is_static_init() {
        w.write("static");
    } else {
        let mmods = method.modifiers.format_java(MemberScope::Method);
        if !mmods.is_empty() {
            let _ = write!(w, "{mmods} ");
        }
        if !method.is_constructor() {
            let _ = write!(w, "{} ", method.return_type);
        }

        let recovered = crate::codegen::kotlin::recover_param_names(method);
        let fn_name = if method.is_constructor() {
            short_class
        } else {
            &method.name
        };
        let _ = write!(w, "{fn_name}(");
        for (i, ty) in method.param_types.iter().enumerate() {
            if i > 0 {
                w.write(", ");
            }
            if let Some(pname) = method
                .param_names
                .get(i)
                .and_then(|n| n.as_ref())
                .or_else(|| recovered.get(&i))
            {
                let _ = write!(w, "{ty} {pname}");
            } else {
                let _ = write!(w, "{ty} p{i}");
            }
        }
        w.write(")");
    }

    if method.blocks.is_empty() {
        w.writeln(";");
        return;
    }

    let (mut ctx, phi_decls) = EmitCtx::new(class_name, method, resources);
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
        let _ = write!(w, "{} ", reg.ty);
        write_reg(w, reg, &ctx);
        w.write(";");
        w.newline();
    }
    if let Some(region) = &method.region {
        emit_region(region, &method.blocks, &mut ctx, w, true);
    } else {
        let last = method.blocks.len().saturating_sub(1);
        for (i, block) in method.blocks.iter().enumerate() {
            emit_block_insns(block, false, i == last, &mut ctx, w);
        }
    }
    w.close_block();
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

fn emit_region(
    region: &Region,
    blocks: &[BasicBlock],
    ctx: &mut EmitCtx<'_>,
    w: &mut SourceWriter,
    is_tail: bool,
) {
    match region {
        Region::Seq(items) => {
            let last = items.len().saturating_sub(1);
            for (i, item) in items.iter().enumerate() {
                emit_region(item, blocks, ctx, w, is_tail && i == last);
            }
        }
        Region::Block(id) => {
            if let Some(blk) = blocks.get(id.0 as usize) {
                emit_block_insns(blk, false, is_tail, ctx, w);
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
                emit_block_insns(blk, true, false, ctx, w);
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
                        let _ = write!(w, "{} ", dst.ty);
                    }
                    write_reg(w, &dst, ctx);
                    w.write(" = (");
                    write_cond_expr(w, *cond, lhs, rhs, ctx);
                    w.write(") ? ");
                    write_typed_operand(w, &t_val, &dst.ty, ctx);
                    w.write(" : ");
                    write_typed_operand(w, &e_val, &dst.ty, ctx);
                    w.write(";");
                    w.newline();
                    return;
                }
                w.write("if (");
                write_cond_expr(w, invert_cond(*cond), lhs, rhs, ctx);
                w.write(")");
                w.open_block();
                emit_region(else_reg, blocks, ctx, w, is_tail);
                w.close_block();
                return;
            }
            if let Some(else_reg) = else_region
                && let Some((dst, t_val, e_val)) =
                    try_extract_ternary(cur_then, else_reg, blocks, ctx)
            {
                if ctx.declared.insert((dst.index, dst.version)) {
                    let _ = write!(w, "{} ", dst.ty);
                }
                write_reg(w, &dst, ctx);
                w.write(" = (");
                write_cond_expr(w, *cond, lhs, rhs, ctx);
                w.write(") ? ");
                write_typed_operand(w, &t_val, &dst.ty, ctx);
                w.write(" : ");
                write_typed_operand(w, &e_val, &dst.ty, ctx);
                w.write(";");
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
            emit_region(cur_then, blocks, ctx, w, false);
            if let Some(else_reg) = else_region
                && !else_empty
            {
                if region_ends_with_exit(cur_then, blocks) {
                    w.close_block();
                    emit_region(else_reg, blocks, ctx, w, is_tail);
                    return;
                } else if let Some(inner_if) = unwrap_single_if(else_reg, blocks, ctx) {
                    w.dedent();
                    w.write("} else ");
                    emit_region(inner_if, blocks, ctx, w, is_tail);
                    return;
                } else {
                    w.dedent();
                    w.write("} else");
                    w.open_block();
                    emit_region(else_reg, blocks, ctx, w, false);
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
            emit_region(body, blocks, ctx, w, false);
            w.close_block();
        }
        Region::DoWhile { cond, body } => {
            w.write("do");
            w.open_block();
            emit_region(body, blocks, ctx, w, false);
            w.dedent();
            w.write("} while (");
            write_cond_expr(w, cond.0, &cond.1, &cond.2, ctx);
            w.write(");");
            w.newline();
        }
        Region::Break => {
            w.writeln("break;");
        }
        Region::Continue => {
            w.writeln("continue;");
        }
        Region::Switch {
            cond_block,
            value,
            cases,
            default,
        } => {
            if let Some(blk) = blocks.get(cond_block.0 as usize) {
                emit_block_insns(blk, true, false, ctx, w);
            }
            w.write("switch (");
            write_operand(w, value, ctx);
            w.write(")");
            w.open_block();
            for (keys, reg) in cases {
                for k in keys {
                    let _ = write!(w, "case {k}:");
                    w.newline();
                }
                w.indent();
                emit_region(reg, blocks, ctx, w, false);
                if !region_ends_with_exit(reg, blocks) {
                    w.writeln("break;");
                }
                w.dedent();
            }
            if let Some(def) = default {
                w.writeln("default:");
                w.indent();
                emit_region(def, blocks, ctx, w, false);
                w.dedent();
            }
            w.close_block();
        }
        Region::TryCatch { body, catches } => {
            w.write("try");
            w.open_block();
            emit_region(body, blocks, ctx, w, false);
            for (catch_ty, reg) in catches {
                w.dedent();
                let ty_name = catch_ty
                    .as_deref()
                    .map(|t| t.rsplit('.').next().unwrap_or(t))
                    .unwrap_or("Throwable");
                let _ = write!(w, "}} catch ({ty_name} e)");
                w.open_block();
                emit_region(reg, blocks, ctx, w, false);
            }
            w.close_block();
        }
    }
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

fn single_phi_copy_block<'a>(
    region: &Region,
    blocks: &[BasicBlock],
    ctx: &'a EmitCtx<'_>,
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
        blk.insns
            .iter()
            .any(|i| !matches!(i.op, Op::Nop | Op::Phi | Op::Jump | Op::Branch))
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
    ctx: &EmitCtx<'_>,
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
    ctx: &EmitCtx<'_>,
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
    ctx: &EmitCtx<'_>,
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

fn is_region_empty(region: &Region, blocks: &[BasicBlock], ctx: &EmitCtx<'_>) -> bool {
    match region {
        Region::Seq(items) => items.iter().all(|item| is_region_empty(item, blocks, ctx)),
        Region::Block(id) => {
            let has_insns = blocks.get(id.0 as usize).is_some_and(|blk| {
                blk.insns
                    .iter()
                    .any(|i| !matches!(i.op, Op::Nop | Op::Phi | Op::Jump | Op::Branch))
            });
            let has_phi_copies = ctx.phi_copies.get(&id.0).is_some_and(|v| !v.is_empty());
            !has_insns && !has_phi_copies
        }
        _ => false,
    }
}

fn write_cond_expr(
    w: &mut SourceWriter,
    cond: Cond,
    lhs: &Operand,
    rhs: &Operand,
    ctx: &EmitCtx<'_>,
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

fn emit_block_insns(
    block: &BasicBlock,
    skip_last_branch: bool,
    is_tail_block: bool,
    ctx: &mut EmitCtx<'_>,
    w: &mut SourceWriter,
) {
    let len = block.insns.len();
    for (i, insn) in block.insns.iter().enumerate() {
        if skip_last_branch && i + 1 == len && (insn.op == Op::Branch || insn.op == Op::Switch) {
            continue;
        }
        if is_tail_block
            && ctx.omit_void_return
            && i + 1 == len
            && insn.op == Op::Return
            && insn.operands.is_empty()
        {
            continue;
        }
        write_insn(w, insn, ctx);
    }
    if let Some(copies) = ctx.phi_copies.get(&block.id.0) {
        for (dst, src) in copies {
            write_reg(w, dst, ctx);
            w.write(" = ");
            write_typed_operand(w, src, &dst.ty, ctx);
            w.write(";");
            w.newline();
        }
    }
}

fn write_assign_lhs(w: &mut SourceWriter, insn: &Instruction, ctx: &mut EmitCtx<'_>) {
    let Some(r) = &insn.dst else {
        return;
    };
    let is_param = r.version == Some(0) && ctx.param_names.contains_key(&r.index);
    if !is_param
        && r.ty != ValueType::VOID
        && !r.ty.is_unresolved()
        && ctx.declared.insert((r.index, r.version))
    {
        let _ = write!(w, "{} ", r.ty);
    }
    write_reg(w, r, ctx);
    w.write(" = ");
}

fn write_opt_operand(w: &mut SourceWriter, op: Option<&Operand>, ctx: &EmitCtx<'_>) {
    if let Some(o) = op {
        write_operand(w, o, ctx);
    }
}

fn write_insn(w: &mut SourceWriter, insn: &Instruction, ctx: &mut EmitCtx<'_>) {
    match insn.op {
        Op::Nop | Op::Phi | Op::Jump | Op::Branch => return,
        Op::Return => match insn.operands.first() {
            Some(op) => {
                w.write("return ");
                let ret_ty = ctx.return_type.clone();
                write_typed_operand(w, op, &ret_ty, ctx);
                w.write(";");
            }
            None => {
                w.write("return;");
            }
        },
        Op::Throw => {
            w.write("throw ");
            write_opt_operand(w, insn.operands.first(), ctx);
            w.write(";");
        }
        Op::Const | Op::Copy | Op::ConstStr => {
            write_assign_lhs(w, insn, ctx);
            if let Some(op) = insn.operands.first() {
                let dst_ty = insn.dst.as_ref().map(|r| &r.ty).unwrap_or(&ValueType::VOID);
                write_typed_operand(w, op, dst_ty, ctx);
            }
            w.write(";");
        }
        Op::ConstClass => {
            write_assign_lhs(w, insn, ctx);
            write_opt_operand(w, insn.operands.first(), ctx);
            w.write(".class;");
        }
        Op::NewObject => {
            write_assign_lhs(w, insn, ctx);
            w.write("new ");
            write_opt_operand(w, insn.operands.first(), ctx);
            w.write("();");
        }
        Op::Construct => {
            write_assign_lhs(w, insn, ctx);
            write_construct_expr(w, insn, ctx);
            w.write(";");
        }
        Op::NewArray => {
            write_assign_lhs(w, insn, ctx);
            w.write("new ");
            write_opt_operand(w, insn.operands.get(1), ctx);
            w.write("[");
            write_opt_operand(w, insn.operands.first(), ctx);
            w.write("];");
        }
        Op::FilledArray => {
            write_assign_lhs(w, insn, ctx);
            w.write("new ");
            if let Some(Operand::Type(ty)) = insn.operands.first() {
                let _ = write!(w, "{ty}");
            } else {
                w.write("Object[]");
            }
            w.write("{");
            for (i, elem) in insn.operands.iter().skip(1).enumerate() {
                if i > 0 {
                    w.write(", ");
                }
                write_operand(w, elem, ctx);
            }
            w.write("};");
        }
        Op::ArrayLen => {
            write_assign_lhs(w, insn, ctx);
            write_opt_operand(w, insn.operands.first(), ctx);
            w.write(".length;");
        }
        Op::ArrayLoad => {
            write_assign_lhs(w, insn, ctx);
            write_opt_operand(w, insn.operands.first(), ctx);
            w.write("[");
            write_opt_operand(w, insn.operands.get(1), ctx);
            w.write("];");
        }
        Op::ArrayStore => {
            write_opt_operand(w, insn.operands.first(), ctx);
            w.write("[");
            write_opt_operand(w, insn.operands.get(1), ctx);
            w.write("] = ");
            write_opt_operand(w, insn.operands.get(2), ctx);
            w.write(";");
        }
        Op::CheckCast => {
            write_assign_lhs(w, insn, ctx);
            w.write("(");
            write_opt_operand(w, insn.operands.get(1), ctx);
            w.write(") ");
            write_opt_operand(w, insn.operands.first(), ctx);
            w.write(";");
        }
        Op::InstanceOf => {
            write_assign_lhs(w, insn, ctx);
            write_opt_operand(w, insn.operands.first(), ctx);
            w.write(" instanceof ");
            write_opt_operand(w, insn.operands.get(1), ctx);
            w.write(";");
        }
        Op::Neg => {
            write_assign_lhs(w, insn, ctx);
            w.write("-");
            write_opt_operand(w, insn.operands.first(), ctx);
            w.write(";");
        }
        Op::Not => {
            write_assign_lhs(w, insn, ctx);
            w.write("~");
            write_opt_operand(w, insn.operands.first(), ctx);
            w.write(";");
        }
        Op::Cast => {
            write_assign_lhs(w, insn, ctx);
            w.write("(");
            if let Some(r) = &insn.dst {
                let _ = write!(w, "{}", r.ty);
            } else {
                w.write("var");
            }
            w.write(") ");
            write_opt_operand(w, insn.operands.first(), ctx);
            w.write(";");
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
                        w.write("++;");
                        w.newline();
                        return;
                    }
                    OpPayload::Binary(BinaryOp::Sub) => {
                        write_reg(w, dst, ctx);
                        w.write("--;");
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
            write_opt_operand(w, insn.operands.first(), ctx);
            let _ = write!(w, " {op_str} ");
            write_opt_operand(w, insn.operands.get(1), ctx);
            w.write(";");
        }
        Op::FieldLoad => {
            let target = match &insn.payload {
                OpPayload::Field { target } => target.as_str(),
                _ => "?",
            };
            write_assign_lhs(w, insn, ctx);
            write_opt_operand(w, insn.operands.first(), ctx);
            let _ = write!(w, ".{target};");
        }
        Op::FieldStore => {
            let target = match &insn.payload {
                OpPayload::Field { target } => target.as_str(),
                _ => "?",
            };
            write_opt_operand(w, insn.operands.get(1), ctx);
            let _ = write!(w, ".{target} = ");
            write_opt_operand(w, insn.operands.first(), ctx);
            w.write(";");
        }
        Op::StaticLoad => {
            let target = match &insn.payload {
                OpPayload::Field { target } => target.as_str(),
                _ => "?",
            };
            write_assign_lhs(w, insn, ctx);
            let _ = write!(w, "{target};");
        }
        Op::StaticStore => {
            let target = match &insn.payload {
                OpPayload::Field { target } => target.as_str(),
                _ => "?",
            };
            let _ = write!(w, "{target} = ");
            write_opt_operand(w, insn.operands.first(), ctx);
            w.write(";");
        }
        Op::Call => {
            if insn.dst.is_some() {
                write_assign_lhs(w, insn, ctx);
            }
            write_call_expr(w, insn, ctx);
            w.write(";");
        }
        Op::CallResult => {
            write_assign_lhs(w, insn, ctx);
            w.write("<result>;");
        }
        Op::CatchException => {
            write_assign_lhs(w, insn, ctx);
            w.write("<exception>;");
        }
        Op::MonitorEnter => {
            w.write("synchronized (");
            write_opt_operand(w, insn.operands.first(), ctx);
            w.write(")");
            w.open_block();
            return;
        }
        Op::MonitorExit => {
            w.close_block();
            return;
        }
        _ => {
            let _ = write!(w, "<{:?}>;", insn.op);
        }
    }
    w.newline();
}

fn write_reg(w: &mut SourceWriter, r: &Reg, ctx: &EmitCtx<'_>) {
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

fn write_typed_operand(
    w: &mut SourceWriter,
    op: &Operand,
    expected_ty: &ValueType,
    ctx: &EmitCtx<'_>,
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

fn write_operand(w: &mut SourceWriter, op: &Operand, ctx: &EmitCtx<'_>) {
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
        Operand::Type(t) => {
            let _ = write!(w, "{t}");
        }
        Operand::Expr(inner) => write_expr(w, inner, ctx),
    }
}

fn write_expr(w: &mut SourceWriter, insn: &Instruction, ctx: &EmitCtx<'_>) {
    match insn.op {
        Op::Const | Op::Copy | Op::ConstStr => write_opt_operand(w, insn.operands.first(), ctx),
        Op::ConstClass => {
            write_opt_operand(w, insn.operands.first(), ctx);
            w.write(".class");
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
                        w.write("++;");
                        w.newline();
                        return;
                    }
                    OpPayload::Binary(BinaryOp::Sub) => {
                        write_reg(w, dst, ctx);
                        w.write("--;");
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
            write_opt_operand(w, insn.operands.first(), ctx);
            let _ = write!(w, " {op_str} ");
            write_opt_operand(w, insn.operands.get(1), ctx);
            w.write(")");
        }
        Op::Neg => {
            w.write("-");
            write_opt_operand(w, insn.operands.first(), ctx);
        }
        Op::Not => {
            w.write("~");
            write_opt_operand(w, insn.operands.first(), ctx);
        }
        Op::Cast => {
            w.write("((");
            if let Some(r) = &insn.dst {
                let _ = write!(w, "{}", r.ty);
            } else {
                w.write("var");
            }
            w.write(") ");
            write_opt_operand(w, insn.operands.first(), ctx);
            w.write(")");
        }
        Op::CheckCast => {
            w.write("((");
            write_opt_operand(w, insn.operands.get(1), ctx);
            w.write(") ");
            write_opt_operand(w, insn.operands.first(), ctx);
            w.write(")");
        }
        Op::InstanceOf => {
            w.write("(");
            write_opt_operand(w, insn.operands.first(), ctx);
            w.write(" instanceof ");
            write_opt_operand(w, insn.operands.get(1), ctx);
            w.write(")");
        }
        Op::ArrayLen => {
            write_opt_operand(w, insn.operands.first(), ctx);
            w.write(".length");
        }
        Op::ArrayLoad => {
            write_opt_operand(w, insn.operands.first(), ctx);
            w.write("[");
            write_opt_operand(w, insn.operands.get(1), ctx);
            w.write("]");
        }
        Op::FieldLoad => {
            let target = match &insn.payload {
                OpPayload::Field { target } => target.as_str(),
                _ => "?",
            };
            write_opt_operand(w, insn.operands.first(), ctx);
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

fn write_arg_list(
    w: &mut SourceWriter,
    args: &[Operand],
    param_types: &[ValueType],
    ctx: &EmitCtx<'_>,
) {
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

fn write_construct_expr(w: &mut SourceWriter, insn: &Instruction, ctx: &EmitCtx<'_>) {
    let (target, param_types) = match &insn.payload {
        OpPayload::Call {
            target,
            param_types,
            ..
        } => (target.as_str(), param_types.as_slice()),
        _ => ("Object", &[][..]),
    };
    let head = target.split('(').next().unwrap_or(target);
    let owner = head.rsplit_once('.').map(|(o, _)| o).unwrap_or(head);
    let short_owner = owner.rsplit('.').next().unwrap_or(owner);
    let _ = write!(w, "new {short_owner}");
    write_arg_list(w, &insn.operands, param_types, ctx);
}

fn write_call_expr(w: &mut SourceWriter, insn: &Instruction, ctx: &EmitCtx<'_>) {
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
            let _ = write!(w, "new {short_owner}");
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

    if kind == CallKind::Static || insn.operands.is_empty() {
        let _ = write!(w, "{short_owner}.{method_name}");
        write_arg_list(w, &insn.operands, param_types, ctx);
        return;
    }

    let args = &insn.operands[1..];
    if kind == CallKind::Super {
        let _ = write!(w, "super.{method_name}");
    } else {
        write_operand(w, &insn.operands[0], ctx);
        let _ = write!(w, ".{method_name}");
    }
    write_arg_list(w, args, param_types, ctx);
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
        assert!(src.contains("int i = 1;"));
        assert!(src.contains("} else {"));
        assert!(src.contains("return i3;"));
    }
}
