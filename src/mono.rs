use std::collections::{HashMap, HashSet};

use crate::ast::*;
use crate::token::Span;
use crate::types::Type;

#[inline]
fn remap_span(span: Span, col_offset: usize) -> Span {
    if col_offset == 0 {
        span
    } else {
        Span::new(span.line, (span.col % 1_000_000) + col_offset)
    }
}

pub fn mangle_type_arg(ty: &Type) -> String {
    match ty {
        Type::Int => "int".into(),
        Type::I8 => "i8".into(),
        Type::I16 => "i16".into(),
        Type::I32 => "i32".into(),
        Type::U8 => "u8".into(),
        Type::U16 => "u16".into(),
        Type::U32 => "u32".into(),
        Type::U64 => "u64".into(),
        Type::F32 => "f32".into(),
        Type::F64 => "f64".into(),
        Type::Bool => "bool".into(),
        Type::Str => "str".into(),
        Type::Bytes => "bytes".into(),
        Type::Void => "void".into(),
        Type::Arena => "arena".into(),
        Type::Range => "range".into(),
        Type::List(inner) => format!("list_{}", mangle_type_arg(inner)),
        Type::Array(inner, len) => format!("arr_{}_{}", len, mangle_type_arg(inner)),
        Type::Map(k, v) => format!("map_{}_{}", mangle_type_arg(k), mangle_type_arg(v)),
        Type::Ptr(inner) => format!("ptr_{}", mangle_type_arg(inner)),
        Type::Thread(inner) => format!("thr_{}", mangle_type_arg(inner)),
        Type::Future(inner) => format!("fut_{}", mangle_type_arg(inner)),
        Type::Chan(inner) => format!("ch_{}", mangle_type_arg(inner)),
        Type::Mutex(inner) => format!("mtx_{}", mangle_type_arg(inner)),
        Type::RwLock(inner) => format!("rw_{}", mangle_type_arg(inner)),
        Type::Result(inner) => format!("res_{}", mangle_type_arg(inner)),
        Type::Struct { module_idx, name } => format!("st{}_{}", module_idx, name),
        Type::Enum { module_idx, name } => format!("en{}_{}", module_idx, name),
        Type::Trait { module_idx, name } => format!("tr{}_{}", module_idx, name),
        Type::Fn { params, ret } => {
            let ps: Vec<String> = params.iter().map(mangle_type_arg).collect();
            format!("fn_{}__r_{}", ps.join("_"), mangle_type_arg(ret))
        }
    }
}

pub fn mangle_inst_name(base: &str, args: &[Type]) -> String {
    let parts: Vec<String> = args.iter().map(mangle_type_arg).collect();
    format!("{}__{}", base, parts.join("__"))
}

pub fn subst_type_expr(te: &TypeExpr, subst: &HashMap<String, TypeExpr>) -> TypeExpr {
    match te {
        TypeExpr::Named(n) => subst.get(n).cloned().unwrap_or_else(|| te.clone()),
        TypeExpr::Qualified { .. } | TypeExpr::Resolved(_) => te.clone(),
        TypeExpr::Generic { module, name, args } => TypeExpr::Generic {
            module: module.clone(),
            name: name.clone(),
            args: args.iter().map(|a| subst_type_expr(a, subst)).collect(),
        },
        TypeExpr::List(inner) => TypeExpr::List(Box::new(subst_type_expr(inner, subst))),
        TypeExpr::Array(inner, len) => TypeExpr::Array(Box::new(subst_type_expr(inner, subst)), *len),
        TypeExpr::Map(k, v) => TypeExpr::Map(
            Box::new(subst_type_expr(k, subst)),
            Box::new(subst_type_expr(v, subst)),
        ),
        TypeExpr::Ptr(inner) => TypeExpr::Ptr(Box::new(subst_type_expr(inner, subst))),
        TypeExpr::Thread(inner) => TypeExpr::Thread(Box::new(subst_type_expr(inner, subst))),
        TypeExpr::Future(inner) => TypeExpr::Future(Box::new(subst_type_expr(inner, subst))),
        TypeExpr::Chan(inner) => TypeExpr::Chan(Box::new(subst_type_expr(inner, subst))),
        TypeExpr::Mutex(inner) => TypeExpr::Mutex(Box::new(subst_type_expr(inner, subst))),
        TypeExpr::RwLock(inner) => TypeExpr::RwLock(Box::new(subst_type_expr(inner, subst))),
        TypeExpr::Result(inner) => TypeExpr::Result(Box::new(subst_type_expr(inner, subst))),
        TypeExpr::Fn { params, ret } => TypeExpr::Fn {
            params: params.iter().map(|p| subst_type_expr(p, subst)).collect(),
            ret: ret.as_ref().map(|r| Box::new(subst_type_expr(r, subst))),
        },
    }
}

pub fn subst_expr(expr: &Expr, subst: &HashMap<String, TypeExpr>, col_offset: usize) -> Expr {
    let kind = match &expr.kind {
        ExprKind::Int(_)
        | ExprKind::Float(_)
        | ExprKind::Str(_)
        | ExprKind::Bool(_)
        | ExprKind::Ident(_) => expr.kind.clone(),
        ExprKind::List(items) => ExprKind::List(
            items
                .iter()
                .map(|e| subst_expr(e, subst, col_offset))
                .collect(),
        ),
        ExprKind::Map(entries) => ExprKind::Map(
            entries
                .iter()
                .map(|(k, v)| (subst_expr(k, subst, col_offset), subst_expr(v, subst, col_offset)))
                .collect(),
        ),
        ExprKind::Range { start, end } => ExprKind::Range {
            start: Box::new(subst_expr(start, subst, col_offset)),
            end: Box::new(subst_expr(end, subst, col_offset)),
        },
        ExprKind::Unary { op, expr: inner } => ExprKind::Unary {
            op: *op,
            expr: Box::new(subst_expr(inner, subst, col_offset)),
        },
        ExprKind::Binary { op, left, right } => ExprKind::Binary {
            op: *op,
            left: Box::new(subst_expr(left, subst, col_offset)),
            right: Box::new(subst_expr(right, subst, col_offset)),
        },
        ExprKind::Call {
            callee,
            type_args,
            args,
        } => ExprKind::Call {
            callee: callee.clone(),
            type_args: type_args.iter().map(|t| subst_type_expr(t, subst)).collect(),
            args: args
                .iter()
                .map(|a| subst_expr(a, subst, col_offset))
                .collect(),
        },
        ExprKind::CallExpr { callee, args } => ExprKind::CallExpr {
            callee: Box::new(subst_expr(callee, subst, col_offset)),
            args: args
                .iter()
                .map(|a| subst_expr(a, subst, col_offset))
                .collect(),
        },
        ExprKind::Lambda {
            params,
            body,
            is_expr_body,
            span,
        } => ExprKind::Lambda {
            params: params
                .iter()
                .map(|p| LambdaParam {
                    name: p.name.clone(),
                    mode: p.mode,
                    ty: p.ty.as_ref().map(|t| subst_type_expr(t, subst)),
                    span: remap_span(p.span, col_offset),
                })
                .collect(),
            body: body
                .iter()
                .map(|s| subst_stmt(s, subst, col_offset))
                .collect(),
            is_expr_body: *is_expr_body,
            span: remap_span(*span, col_offset),
        },
        ExprKind::MethodCall {
            object,
            method,
            type_args,
            args,
        } => ExprKind::MethodCall {
            object: Box::new(subst_expr(object, subst, col_offset)),
            method: method.clone(),
            type_args: type_args.iter().map(|t| subst_type_expr(t, subst)).collect(),
            args: args
                .iter()
                .map(|a| subst_expr(a, subst, col_offset))
                .collect(),
        },
        ExprKind::StructLit {
            name,
            type_args,
            fields,
        } => ExprKind::StructLit {
            name: name.clone(),
            type_args: type_args.iter().map(|t| subst_type_expr(t, subst)).collect(),
            fields: fields
                .iter()
                .map(|(fnm, fv)| (fnm.clone(), subst_expr(fv, subst, col_offset)))
                .collect(),
        },
        ExprKind::ModuleStructLit {
            module,
            name,
            type_args,
            fields,
        } => ExprKind::ModuleStructLit {
            module: module.clone(),
            name: name.clone(),
            type_args: type_args.iter().map(|t| subst_type_expr(t, subst)).collect(),
            fields: fields
                .iter()
                .map(|(fnm, fv)| (fnm.clone(), subst_expr(fv, subst, col_offset)))
                .collect(),
        },
        ExprKind::FieldAccess {
            object,
            field,
            type_args,
        } => ExprKind::FieldAccess {
            object: Box::new(subst_expr(object, subst, col_offset)),
            field: field.clone(),
            type_args: type_args.iter().map(|t| subst_type_expr(t, subst)).collect(),
        },
        ExprKind::GenericRef { name, type_args } => ExprKind::GenericRef {
            name: name.clone(),
            type_args: type_args.iter().map(|t| subst_type_expr(t, subst)).collect(),
        },
        ExprKind::Index { object, index } => ExprKind::Index {
            object: Box::new(subst_expr(object, subst, col_offset)),
            index: Box::new(subst_expr(index, subst, col_offset)),
        },
        ExprKind::Cast { expr: inner, ty } => ExprKind::Cast {
            expr: Box::new(subst_expr(inner, subst, col_offset)),
            ty: subst_type_expr(ty, subst),
        },
        ExprKind::Ok(inner) => ExprKind::Ok(Box::new(subst_expr(inner, subst, col_offset))),
        ExprKind::Err(inner) => ExprKind::Err(Box::new(subst_expr(inner, subst, col_offset))),
        ExprKind::Try(inner) => ExprKind::Try(Box::new(subst_expr(inner, subst, col_offset))),
        ExprKind::Await(inner) => ExprKind::Await(Box::new(subst_expr(inner, subst, col_offset))),
        ExprKind::Spawn {
            module,
            callee,
            type_args,
            args,
        } => ExprKind::Spawn {
            module: module.clone(),
            callee: callee.clone(),
            type_args: type_args.iter().map(|t| subst_type_expr(t, subst)).collect(),
            args: args
                .iter()
                .map(|a| subst_expr(a, subst, col_offset))
                .collect(),
        },
    };
    Expr {
        kind,
        span: remap_span(expr.span, col_offset),
    }
}

pub fn subst_target(
    target: &AssignTarget,
    subst: &HashMap<String, TypeExpr>,
    col_offset: usize,
) -> AssignTarget {
    match target {
        AssignTarget::Var(n) => AssignTarget::Var(n.clone()),
        AssignTarget::Field { object, field } => AssignTarget::Field {
            object: subst_expr(object, subst, col_offset),
            field: field.clone(),
        },
        AssignTarget::Index { object, index } => AssignTarget::Index {
            object: subst_expr(object, subst, col_offset),
            index: subst_expr(index, subst, col_offset),
        },
    }
}

pub fn subst_stmt(stmt: &Stmt, subst: &HashMap<String, TypeExpr>, col_offset: usize) -> Stmt {
    match stmt {
        Stmt::Let {
            name,
            ty,
            value,
            span,
        } => Stmt::Let {
            name: name.clone(),
            ty: ty.as_ref().map(|t| subst_type_expr(t, subst)),
            value: subst_expr(value, subst, col_offset),
            span: remap_span(*span, col_offset),
        },
        Stmt::Set {
            target,
            value,
            span,
        } => Stmt::Set {
            target: subst_target(target, subst, col_offset),
            value: subst_expr(value, subst, col_offset),
            span: remap_span(*span, col_offset),
        },
        Stmt::Write {
            values,
            newline,
            span,
        } => Stmt::Write {
            values: values
                .iter()
                .map(|v| subst_expr(v, subst, col_offset))
                .collect(),
            newline: *newline,
            span: remap_span(*span, col_offset),
        },
        Stmt::If {
            cond,
            then_body,
            else_body,
            span,
        } => Stmt::If {
            cond: subst_expr(cond, subst, col_offset),
            then_body: then_body
                .iter()
                .map(|s| subst_stmt(s, subst, col_offset))
                .collect(),
            else_body: else_body
                .iter()
                .map(|s| subst_stmt(s, subst, col_offset))
                .collect(),
            span: remap_span(*span, col_offset),
        },
        Stmt::Match {
            expr,
            cases,
            else_body,
            span,
        } => Stmt::Match {
            expr: subst_expr(expr, subst, col_offset),
            cases: cases
                .iter()
                .map(|c| MatchCase {
                    module: c.module.clone(),
                    enum_name: c.enum_name.clone(),
                    type_args: c.type_args.iter().map(|t| subst_type_expr(t, subst)).collect(),
                    variant: c.variant.clone(),
                    bindings: c
                        .bindings
                        .iter()
                        .map(|(bn, bsp)| (bn.clone(), remap_span(*bsp, col_offset)))
                        .collect(),
                    body: c
                        .body
                        .iter()
                        .map(|s| subst_stmt(s, subst, col_offset))
                        .collect(),
                    span: remap_span(c.span, col_offset),
                })
                .collect(),
            else_body: else_body
                .iter()
                .map(|s| subst_stmt(s, subst, col_offset))
                .collect(),
            span: remap_span(*span, col_offset),
        },
        Stmt::RepeatWhile { cond, body, span } => Stmt::RepeatWhile {
            cond: subst_expr(cond, subst, col_offset),
            body: body
                .iter()
                .map(|s| subst_stmt(s, subst, col_offset))
                .collect(),
            span: remap_span(*span, col_offset),
        },
        Stmt::RepeatIn {
            var,
            val_var,
            iter,
            body,
            span,
        } => Stmt::RepeatIn {
            var: var.clone(),
            val_var: val_var.clone(),
            iter: subst_expr(iter, subst, col_offset),
            body: body
                .iter()
                .map(|s| subst_stmt(s, subst, col_offset))
                .collect(),
            span: remap_span(*span, col_offset),
        },
        Stmt::Return { value, span } => Stmt::Return {
            value: value.as_ref().map(|v| subst_expr(v, subst, col_offset)),
            span: remap_span(*span, col_offset),
        },
        Stmt::Break { span } => Stmt::Break {
            span: remap_span(*span, col_offset),
        },
        Stmt::Continue { span } => Stmt::Continue {
            span: remap_span(*span, col_offset),
        },
        Stmt::Arena {
            name,
            size,
            body,
            span,
        } => Stmt::Arena {
            name: name.clone(),
            size: size.as_ref().map(|s| subst_expr(s, subst, col_offset)),
            body: body
                .iter()
                .map(|s| subst_stmt(s, subst, col_offset))
                .collect(),
            span: remap_span(*span, col_offset),
        },
        Stmt::Unsafe { body, span } => Stmt::Unsafe {
            body: body
                .iter()
                .map(|s| subst_stmt(s, subst, col_offset))
                .collect(),
            span: remap_span(*span, col_offset),
        },
        Stmt::Assert { cond, msg, span } => Stmt::Assert {
            cond: subst_expr(cond, subst, col_offset),
            msg: msg.as_ref().map(|m| subst_expr(m, subst, col_offset)),
            span: remap_span(*span, col_offset),
        },
        Stmt::Expr { expr, span } => Stmt::Expr {
            expr: subst_expr(expr, subst, col_offset),
            span: remap_span(*span, col_offset),
        },
    }
}

pub fn subst_fn_decl(
    f: &FnDecl,
    inst_name: String,
    subst: &HashMap<String, TypeExpr>,
    col_offset: usize,
) -> FnDecl {
    FnDecl {
        name: inst_name,
        type_params: Vec::new(),
        params: f
            .params
            .iter()
            .map(|p| Param {
                name: p.name.clone(),
                mode: p.mode,
                ty: subst_type_expr(&p.ty, subst),
                span: remap_span(p.span, col_offset),
            })
            .collect(),
        return_type: f.return_type.as_ref().map(|t| subst_type_expr(t, subst)),
        body: f
            .body
            .iter()
            .map(|s| subst_stmt(s, subst, col_offset))
            .collect(),
        is_async: f.is_async,
        span: remap_span(f.span, col_offset),
    }
}

pub fn subst_struct_decl(
    s: &StructDecl,
    inst_name: String,
    subst: &HashMap<String, TypeExpr>,
    col_offset: usize,
) -> StructDecl {
    StructDecl {
        name: inst_name,
        type_params: Vec::new(),
        traits: s
            .traits
            .iter()
            .map(|(t, sp)| (subst_type_expr(t, subst), remap_span(*sp, col_offset)))
            .collect(),
        fields: s
            .fields
            .iter()
            .map(|f| FieldDecl {
                name: f.name.clone(),
                ty: subst_type_expr(&f.ty, subst),
                span: remap_span(f.span, col_offset),
            })
            .collect(),
        methods: s
            .methods
            .iter()
            .map(|m| MethodDecl {
                name: m.name.clone(),
                self_mode: m.self_mode,
                self_span: remap_span(m.self_span, col_offset),
                params: m
                    .params
                    .iter()
                    .map(|p| Param {
                        name: p.name.clone(),
                        mode: p.mode,
                        ty: subst_type_expr(&p.ty, subst),
                        span: remap_span(p.span, col_offset),
                    })
                    .collect(),
                return_type: m.return_type.as_ref().map(|t| subst_type_expr(t, subst)),
                body: m
                    .body
                    .iter()
                    .map(|st| subst_stmt(st, subst, col_offset))
                    .collect(),
                span: remap_span(m.span, col_offset),
            })
            .collect(),
        span: remap_span(s.span, col_offset),
    }
}

pub fn subst_enum_decl(
    e: &EnumDecl,
    inst_name: String,
    subst: &HashMap<String, TypeExpr>,
    col_offset: usize,
) -> EnumDecl {
    EnumDecl {
        name: inst_name,
        type_params: Vec::new(),
        variants: e
            .variants
            .iter()
            .map(|v| EnumVariantDecl {
                name: v.name.clone(),
                fields: v
                    .fields
                    .iter()
                    .map(|f| FieldDecl {
                        name: f.name.clone(),
                        ty: subst_type_expr(&f.ty, subst),
                        span: remap_span(f.span, col_offset),
                    })
                    .collect(),
                span: remap_span(v.span, col_offset),
            })
            .collect(),
        span: remap_span(e.span, col_offset),
    }
}

pub fn unify_type_expr(
    pattern: &TypeExpr,
    actual: &Type,
    pat_mod: usize,
    pat_imports: &HashMap<String, usize>,
    tp_set: &HashSet<String>,
    bindings: &mut HashMap<String, Type>,
    struct_origins: &HashMap<(usize, String), (usize, String, Vec<Type>)>,
    enum_origins: &HashMap<(usize, String), (usize, String, Vec<Type>)>,
) {
    match pattern {
        TypeExpr::Named(n) if tp_set.contains(n) => {
            bindings.entry(n.clone()).or_insert_with(|| actual.clone());
        }
        TypeExpr::List(p_inner) => {
            if let Type::List(a_inner) = actual {
                unify_type_expr(
                    p_inner,
                    a_inner,
                    pat_mod,
                    pat_imports,
                    tp_set,
                    bindings,
                    struct_origins,
                    enum_origins,
                );
            }
        }
        TypeExpr::Array(p_inner, plen) => {
            if let Type::Array(a_inner, alen) = actual {
                if plen == alen {
                    unify_type_expr(
                        p_inner,
                        a_inner,
                        pat_mod,
                        pat_imports,
                        tp_set,
                        bindings,
                        struct_origins,
                        enum_origins,
                    );
                }
            }
        }
        TypeExpr::Map(pk, pv) => {
            if let Type::Map(ak, av) = actual {
                unify_type_expr(
                    pk,
                    ak,
                    pat_mod,
                    pat_imports,
                    tp_set,
                    bindings,
                    struct_origins,
                    enum_origins,
                );
                unify_type_expr(
                    pv,
                    av,
                    pat_mod,
                    pat_imports,
                    tp_set,
                    bindings,
                    struct_origins,
                    enum_origins,
                );
            }
        }
        TypeExpr::Ptr(p_inner) => {
            if let Type::Ptr(a_inner) = actual {
                unify_type_expr(
                    p_inner,
                    a_inner,
                    pat_mod,
                    pat_imports,
                    tp_set,
                    bindings,
                    struct_origins,
                    enum_origins,
                );
            }
        }
        TypeExpr::Thread(p_inner) => {
            if let Type::Thread(a_inner) = actual {
                unify_type_expr(
                    p_inner,
                    a_inner,
                    pat_mod,
                    pat_imports,
                    tp_set,
                    bindings,
                    struct_origins,
                    enum_origins,
                );
            }
        }
        TypeExpr::Future(p_inner) => {
            if let Type::Future(a_inner) = actual {
                unify_type_expr(
                    p_inner,
                    a_inner,
                    pat_mod,
                    pat_imports,
                    tp_set,
                    bindings,
                    struct_origins,
                    enum_origins,
                );
            }
        }
        TypeExpr::Chan(p_inner) => {
            if let Type::Chan(a_inner) = actual {
                unify_type_expr(
                    p_inner,
                    a_inner,
                    pat_mod,
                    pat_imports,
                    tp_set,
                    bindings,
                    struct_origins,
                    enum_origins,
                );
            }
        }
        TypeExpr::Mutex(p_inner) => {
            if let Type::Mutex(a_inner) = actual {
                unify_type_expr(
                    p_inner,
                    a_inner,
                    pat_mod,
                    pat_imports,
                    tp_set,
                    bindings,
                    struct_origins,
                    enum_origins,
                );
            }
        }
        TypeExpr::RwLock(p_inner) => {
            if let Type::RwLock(a_inner) = actual {
                unify_type_expr(
                    p_inner,
                    a_inner,
                    pat_mod,
                    pat_imports,
                    tp_set,
                    bindings,
                    struct_origins,
                    enum_origins,
                );
            }
        }
        TypeExpr::Result(p_inner) => {
            if let Type::Result(a_inner) = actual {
                unify_type_expr(
                    p_inner,
                    a_inner,
                    pat_mod,
                    pat_imports,
                    tp_set,
                    bindings,
                    struct_origins,
                    enum_origins,
                );
            }
        }
        TypeExpr::Fn { params, ret } => {
            if let Type::Fn {
                params: a_params,
                ret: a_ret,
            } = actual
            {
                for (pp, ap) in params.iter().zip(a_params.iter()) {
                    unify_type_expr(
                        pp,
                        ap,
                        pat_mod,
                        pat_imports,
                        tp_set,
                        bindings,
                        struct_origins,
                        enum_origins,
                    );
                }
                if let Some(pr) = ret {
                    unify_type_expr(
                        pr,
                        a_ret,
                        pat_mod,
                        pat_imports,
                        tp_set,
                        bindings,
                        struct_origins,
                        enum_origins,
                    );
                }
            }
        }
        TypeExpr::Generic { module, name, args } => {
            let target_mod = match module {
                Some(alias) => match pat_imports.get(alias) {
                    Some(&idx) => idx,
                    None => return,
                },
                None => pat_mod,
            };
            let concrete_args_opt = match actual {
                Type::Struct {
                    module_idx,
                    name: inst_name,
                } => struct_origins
                    .get(&(*module_idx, inst_name.clone()))
                    .and_then(|(om, ob, oa)| {
                        if *om == target_mod && ob == name {
                            Some(oa)
                        } else {
                            None
                        }
                    }),
                Type::Enum {
                    module_idx,
                    name: inst_name,
                } => enum_origins
                    .get(&(*module_idx, inst_name.clone()))
                    .and_then(|(om, ob, oa)| {
                        if *om == target_mod && ob == name {
                            Some(oa)
                        } else {
                            None
                        }
                    }),
                _ => None,
            };
            if let Some(concrete_args) = concrete_args_opt {
                for (p_arg, a_ty) in args.iter().zip(concrete_args.iter()) {
                    unify_type_expr(
                        p_arg,
                        a_ty,
                        pat_mod,
                        pat_imports,
                        tp_set,
                        bindings,
                        struct_origins,
                        enum_origins,
                    );
                }
            }
        }
        _ => {}
    }
}
