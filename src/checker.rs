use std::collections::{BTreeMap, HashMap, HashSet};

use crate::ast::*;
use crate::module::{fnv1a_64, LoadedModule, ProjectGraph};
use crate::mono::{
    mangle_inst_name, subst_enum_decl, subst_fn_decl, subst_struct_decl, unify_type_expr,
};
use crate::token::Span;
use crate::types::{EnumInfo, EnumVariantInfo, FnSig, MethodSig, StructInfo, TraitInfo, Type};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeError {
    pub message: String,
    pub span: Span,
}

impl std::fmt::Display for TypeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}:{}: {}", self.span.line, self.span.col, self.message)
    }
}

#[derive(Debug, Clone)]
struct VarInfo {
    ty: Type,
    param_mode: Option<ParamMode>,
    moved: bool,
    scope_depth: usize,
    arena_depth: Option<usize>,
    arena_gen: usize,
    arena_source: Option<(String, usize)>,
}

#[derive(Debug, Clone)]
pub struct ClosureMeta {
    pub captures: Vec<(String, Type)>,
    pub params: Vec<(String, ParamMode, Type)>,
    pub ret: Type,
}

#[derive(Debug, Clone)]
pub struct CheckedModule {
    pub module_idx: usize,
    pub c_prefix: String,
    pub is_entry: bool,
    pub has_explicit_main: bool,
    pub imports: HashMap<String, usize>,
    pub functions: HashMap<String, FnSig>,
    pub expr_types: HashMap<(usize, usize), Type>,
    pub var_types: HashMap<(usize, usize), Type>,
    pub module_calls: HashMap<(usize, usize), (usize, String)>,
    pub enum_variants: HashMap<(usize, usize), (usize, String, String)>,
    pub struct_method_calls: HashMap<(usize, usize), (usize, String, String)>,
    pub trait_method_calls: HashMap<(usize, usize), (usize, String, String)>,
    pub spawn_targets: HashMap<(usize, usize), (usize, String)>,
    pub struct_lit_targets: HashMap<(usize, usize), (usize, String)>,
    pub bare_map_keys: HashMap<(usize, usize), String>,
    pub closures: HashMap<(usize, usize), ClosureMeta>,
    pub fn_value_refs: HashMap<(usize, usize), (usize, String)>,
    pub iface_hash: u64,
}

#[derive(Debug, Clone)]
pub struct CheckedProject {
    pub modules: Vec<CheckedModule>,
    pub programs: Vec<Program>,
    pub entry_idx: usize,
    pub all_structs: HashMap<(usize, String), StructInfo>,
    pub all_enums: HashMap<(usize, String), EnumInfo>,
    pub all_traits: HashMap<(usize, String), TraitInfo>,
    pub all_module_prefixes: Vec<String>,
}

pub(crate) struct MonoState {
    pub(crate) generic_structs: HashMap<(usize, String), StructDecl>,
    pub(crate) generic_enums: HashMap<(usize, String), EnumDecl>,
    pub(crate) generic_fns: HashMap<(usize, String), FnDecl>,
    pub(crate) all_structs: HashMap<(usize, String), StructInfo>,
    pub(crate) all_enums: HashMap<(usize, String), EnumInfo>,
    pub(crate) all_traits: HashMap<(usize, String), TraitInfo>,
    pub(crate) all_functions: HashMap<(usize, String), FnSig>,
    pub(crate) instantiated_structs: HashMap<(usize, String, Vec<Type>), String>,
    pub(crate) instantiated_enums: HashMap<(usize, String, Vec<Type>), String>,
    pub(crate) instantiated_fns: HashMap<(usize, String, Vec<Type>), String>,
    pub(crate) struct_origins: HashMap<(usize, String), (usize, String, Vec<Type>)>,
    pub(crate) enum_origins: HashMap<(usize, String), (usize, String, Vec<Type>)>,
    pub(crate) pending_structs: Vec<(usize, StructDecl)>,
    pub(crate) pending_fns: Vec<(usize, FnDecl)>,
    pub(crate) mono_programs: Vec<Program>,
    pub(crate) module_imports: Vec<HashMap<String, usize>>,
    pub(crate) next_inst_id: usize,
}

impl MonoState {
    fn resolve_struct_decl(
        &mut self,
        mod_idx: usize,
        s: &StructDecl,
    ) -> Result<StructInfo, (usize, TypeError)> {
        let imports = self.module_imports[mod_idx].clone();
        let mut impl_traits: Vec<(usize, String)> = Vec::new();
        for (t_expr, t_span) in &s.traits {
            let resolved = resolve_type_for_module(t_expr, *t_span, mod_idx, &imports, self)
                .map_err(|e| (mod_idx, e))?;
            match resolved {
                Type::Trait { module_idx, name } => {
                    if impl_traits.contains(&(module_idx, name.clone())) {
                        return Err((
                            mod_idx,
                            TypeError {
                                message: format!(
                                    "struct '{}' lists trait '{}' more than once",
                                    s.name, name
                                ),
                                span: *t_span,
                            },
                        ));
                    }
                    impl_traits.push((module_idx, name));
                }
                other => {
                    return Err((
                        mod_idx,
                        TypeError {
                            message: format!(
                                "'{}' is not a trait (expected trait name after 'with')",
                                other.display_name()
                            ),
                            span: *t_span,
                        },
                    ));
                }
            }
        }

        let mut fields = Vec::new();
        for f in &s.fields {
            let ty = resolve_type_for_module(&f.ty, f.span, mod_idx, &imports, self)
                .map_err(|e| (mod_idx, e))?;
            ensure_no_trait(&ty, f.span).map_err(|e| (mod_idx, e))?;
            if matches!(ty, Type::Bytes | Type::Arena) {
                return Err((
                    mod_idx,
                    TypeError {
                        message: "arena references cannot be stored inside a struct".into(),
                        span: f.span,
                    },
                ));
            }
            if fields.iter().any(|(n, _)| n == &f.name) {
                return Err((
                    mod_idx,
                    TypeError {
                        message: format!("duplicate field '{}' in struct '{}'", f.name, s.name),
                        span: f.span,
                    },
                ));
            }
            fields.push((f.name.clone(), ty));
        }

        let mut methods: Vec<MethodSig> = Vec::new();
        for md in &s.methods {
            if methods.iter().any(|x| x.name == md.name) {
                return Err((
                    mod_idx,
                    TypeError {
                        message: format!("duplicate method '{}' in struct '{}'", md.name, s.name),
                        span: md.span,
                    },
                ));
            }
            let mut params = Vec::new();
            for p in &md.params {
                if p.name == "self" {
                    return Err((
                        mod_idx,
                        TypeError {
                            message: "duplicate 'self' parameter".into(),
                            span: p.span,
                        },
                    ));
                }
                let pty = resolve_type_for_module(&p.ty, p.span, mod_idx, &imports, self)
                    .map_err(|e| (mod_idx, e))?;
                ensure_no_trait(&pty, p.span).map_err(|e| (mod_idx, e))?;
                params.push((p.name.clone(), p.mode, pty));
            }
            let return_type = match &md.return_type {
                Some(rt) => {
                    let t = resolve_type_for_module(rt, md.span, mod_idx, &imports, self)
                        .map_err(|e| (mod_idx, e))?;
                    ensure_no_trait(&t, md.span).map_err(|e| (mod_idx, e))?;
                    t
                }
                None => Type::Void,
            };
            methods.push(MethodSig {
                name: md.name.clone(),
                self_mode: md.self_mode,
                params,
                return_type,
            });
        }

        for (tmod, tname) in &impl_traits {
            let tinfo = self.all_traits.get(&(*tmod, tname.clone())).unwrap();
            for req in &tinfo.methods {
                let found = methods.iter().find(|m| m.name == req.name).ok_or_else(|| {
                    (
                        mod_idx,
                        TypeError {
                            message: format!(
                                "struct '{}' must implement method '{}' from trait '{}'",
                                s.name, req.name, tname
                            ),
                            span: s.span,
                        },
                    )
                })?;
                let params_match = found.self_mode == req.self_mode
                    && found.return_type == req.return_type
                    && found.params.len() == req.params.len()
                    && found
                        .params
                        .iter()
                        .zip(req.params.iter())
                        .all(|((_, am, at), (_, bm, bt))| am == bm && at == bt);
                if !params_match {
                    return Err((
                        mod_idx,
                        TypeError {
                            message: format!(
                                "method '{}.{}' does not match signature required by trait '{}'",
                                s.name, req.name, tname
                            ),
                            span: s.span,
                        },
                    ));
                }
            }
        }

        Ok(StructInfo {
            module_idx: mod_idx,
            name: s.name.clone(),
            traits: impl_traits,
            fields,
            methods,
        })
    }

    fn resolve_enum_decl(
        &mut self,
        mod_idx: usize,
        e: &EnumDecl,
    ) -> Result<EnumInfo, (usize, TypeError)> {
        let imports = self.module_imports[mod_idx].clone();
        let mut variants: Vec<EnumVariantInfo> = Vec::new();
        for v in &e.variants {
            if variants.iter().any(|x| x.name == v.name) {
                return Err((
                    mod_idx,
                    TypeError {
                        message: format!("duplicate variant '{}' in enum '{}'", v.name, e.name),
                        span: v.span,
                    },
                ));
            }
            let mut fields = Vec::new();
            for f in &v.fields {
                let ty = resolve_type_for_module(&f.ty, f.span, mod_idx, &imports, self)
                    .map_err(|e| (mod_idx, e))?;
                ensure_no_trait(&ty, f.span).map_err(|e| (mod_idx, e))?;
                if matches!(ty, Type::Bytes | Type::Arena) {
                    return Err((
                        mod_idx,
                        TypeError {
                            message: "arena references cannot be stored inside an enum".into(),
                            span: f.span,
                        },
                    ));
                }
                if fields.iter().any(|(n, _)| n == &f.name) {
                    return Err((
                        mod_idx,
                        TypeError {
                            message: format!(
                                "duplicate field '{}' in variant '{}.{}'",
                                f.name, e.name, v.name
                            ),
                            span: f.span,
                        },
                    ));
                }
                fields.push((f.name.clone(), ty));
            }
            variants.push(EnumVariantInfo {
                name: v.name.clone(),
                fields,
            });
        }
        Ok(EnumInfo {
            module_idx: mod_idx,
            name: e.name.clone(),
            variants,
        })
    }

    fn resolve_fn_sig(
        &mut self,
        mod_idx: usize,
        f: &FnDecl,
    ) -> Result<FnSig, (usize, TypeError)> {
        let imports = self.module_imports[mod_idx].clone();
        let mut params = Vec::new();
        for p in &f.params {
            let ty = resolve_type_for_module(&p.ty, p.span, mod_idx, &imports, self)
                .map_err(|e| (mod_idx, e))?;
            if !matches!(ty, Type::Trait { .. }) {
                ensure_no_trait(&ty, p.span).map_err(|e| (mod_idx, e))?;
            }
            params.push((p.name.clone(), p.mode, ty));
        }
        let return_type = match &f.return_type {
            Some(t) => {
                let rt = resolve_type_for_module(t, f.span, mod_idx, &imports, self)
                    .map_err(|e| (mod_idx, e))?;
                ensure_no_trait(&rt, f.span).map_err(|e| (mod_idx, e))?;
                rt
            }
            None => Type::Void,
        };
        Ok(FnSig {
            module_idx: mod_idx,
            name: f.name.clone(),
            params,
            return_type,
            is_extern: false,
            is_async: f.is_async,
        })
    }

    fn instantiate_struct(
        &mut self,
        mod_idx: usize,
        base_name: &str,
        args: Vec<Type>,
        span: Span,
    ) -> Result<String, TypeError> {
        let cache_key = (mod_idx, base_name.to_string(), args.clone());
        if let Some(existing) = self.instantiated_structs.get(&cache_key) {
            return Ok(existing.clone());
        }
        let template = self
            .generic_structs
            .get(&(mod_idx, base_name.to_string()))
            .ok_or_else(|| TypeError {
                message: format!("unknown generic struct '{}'", base_name),
                span,
            })?
            .clone();
        if args.len() != template.type_params.len() {
            return Err(TypeError {
                message: format!(
                    "generic struct '{}' expects {} type argument(s), got {}",
                    base_name,
                    template.type_params.len(),
                    args.len()
                ),
                span,
            });
        }
        let inst_name = mangle_inst_name(base_name, &args);
        let subst: HashMap<String, TypeExpr> = template
            .type_params
            .iter()
            .zip(args.iter())
            .map(|(tp, ty)| (tp.clone(), TypeExpr::Resolved(ty.clone())))
            .collect();
        self.next_inst_id += 1;
        let col_offset = self.next_inst_id * 1_000_000;
        let concrete_decl = subst_struct_decl(&template, inst_name.clone(), &subst, col_offset);
        self.instantiated_structs.insert(cache_key, inst_name.clone());
        self.struct_origins
            .insert((mod_idx, inst_name.clone()), (mod_idx, base_name.to_string(), args));
        self.all_structs.insert(
            (mod_idx, inst_name.clone()),
            StructInfo {
                module_idx: mod_idx,
                name: inst_name.clone(),
                traits: Vec::new(),
                fields: Vec::new(),
                methods: Vec::new(),
            },
        );
        let sinfo = self
            .resolve_struct_decl(mod_idx, &concrete_decl)
            .map_err(|(_, e)| e)?;
        self.all_structs.insert((mod_idx, inst_name.clone()), sinfo);
        self.pending_structs.push((mod_idx, concrete_decl.clone()));
        self.mono_programs[mod_idx]
            .items
            .push(TopItem::Struct(concrete_decl));
        Ok(inst_name)
    }

    fn instantiate_enum(
        &mut self,
        mod_idx: usize,
        base_name: &str,
        args: Vec<Type>,
        span: Span,
    ) -> Result<String, TypeError> {
        let cache_key = (mod_idx, base_name.to_string(), args.clone());
        if let Some(existing) = self.instantiated_enums.get(&cache_key) {
            return Ok(existing.clone());
        }
        let template = self
            .generic_enums
            .get(&(mod_idx, base_name.to_string()))
            .ok_or_else(|| TypeError {
                message: format!("unknown generic enum '{}'", base_name),
                span,
            })?
            .clone();
        if args.len() != template.type_params.len() {
            return Err(TypeError {
                message: format!(
                    "generic enum '{}' expects {} type argument(s), got {}",
                    base_name,
                    template.type_params.len(),
                    args.len()
                ),
                span,
            });
        }
        let inst_name = mangle_inst_name(base_name, &args);
        let subst: HashMap<String, TypeExpr> = template
            .type_params
            .iter()
            .zip(args.iter())
            .map(|(tp, ty)| (tp.clone(), TypeExpr::Resolved(ty.clone())))
            .collect();
        self.next_inst_id += 1;
        let col_offset = self.next_inst_id * 1_000_000;
        let concrete_decl = subst_enum_decl(&template, inst_name.clone(), &subst, col_offset);
        self.instantiated_enums.insert(cache_key, inst_name.clone());
        self.enum_origins
            .insert((mod_idx, inst_name.clone()), (mod_idx, base_name.to_string(), args));
        self.all_enums.insert(
            (mod_idx, inst_name.clone()),
            EnumInfo {
                module_idx: mod_idx,
                name: inst_name.clone(),
                variants: Vec::new(),
            },
        );
        let einfo = self
            .resolve_enum_decl(mod_idx, &concrete_decl)
            .map_err(|(_, e)| e)?;
        self.all_enums.insert((mod_idx, inst_name.clone()), einfo);
        self.mono_programs[mod_idx]
            .items
            .push(TopItem::Enum(concrete_decl));
        Ok(inst_name)
    }

    fn instantiate_fn(
        &mut self,
        mod_idx: usize,
        base_name: &str,
        args: Vec<Type>,
        span: Span,
    ) -> Result<String, TypeError> {
        let cache_key = (mod_idx, base_name.to_string(), args.clone());
        if let Some(existing) = self.instantiated_fns.get(&cache_key) {
            return Ok(existing.clone());
        }
        let template = self
            .generic_fns
            .get(&(mod_idx, base_name.to_string()))
            .ok_or_else(|| TypeError {
                message: format!("unknown generic function '{}'", base_name),
                span,
            })?
            .clone();
        if args.len() != template.type_params.len() {
            return Err(TypeError {
                message: format!(
                    "generic function '{}' expects {} type argument(s), got {}",
                    base_name,
                    template.type_params.len(),
                    args.len()
                ),
                span,
            });
        }
        let inst_name = mangle_inst_name(base_name, &args);
        let subst: HashMap<String, TypeExpr> = template
            .type_params
            .iter()
            .zip(args.iter())
            .map(|(tp, ty)| (tp.clone(), TypeExpr::Resolved(ty.clone())))
            .collect();
        self.next_inst_id += 1;
        let col_offset = self.next_inst_id * 1_000_000;
        let concrete_decl = subst_fn_decl(&template, inst_name.clone(), &subst, col_offset);
        let sig = self
            .resolve_fn_sig(mod_idx, &concrete_decl)
            .map_err(|(_, e)| e)?;
        self.instantiated_fns.insert(cache_key, inst_name.clone());
        self.all_functions.insert((mod_idx, inst_name.clone()), sig);
        self.pending_fns.push((mod_idx, concrete_decl.clone()));
        self.mono_programs[mod_idx]
            .items
            .push(TopItem::Fn(concrete_decl));
        Ok(inst_name)
    }
}

struct ActiveLambda {
    outer_scope_top: usize,
    infer_ret: Option<Option<Type>>,
    used_try: Option<Span>,
    captures: Vec<(String, Type)>,
    seen: HashSet<String>,
}

pub struct Checker<'a> {
    module_idx: usize,
    imports: &'a HashMap<String, usize>,
    mono: &'a mut MonoState,
    builtins: &'a HashMap<String, FnSig>,
    scopes: Vec<HashMap<String, VarInfo>>,
    current_return: Option<Type>,
    unsafe_depth: usize,
    arena_depth: usize,
    loop_depth: usize,
    loop_borrowed_collections: Vec<(String, &'static str)>,
    active_lambdas: Vec<ActiveLambda>,
    expr_types: HashMap<(usize, usize), Type>,
    var_types: HashMap<(usize, usize), Type>,
    module_calls: HashMap<(usize, usize), (usize, String)>,
    enum_variants: HashMap<(usize, usize), (usize, String, String)>,
    struct_method_calls: HashMap<(usize, usize), (usize, String, String)>,
    trait_method_calls: HashMap<(usize, usize), (usize, String, String)>,
    spawn_targets: HashMap<(usize, usize), (usize, String)>,
    struct_lit_targets: HashMap<(usize, usize), (usize, String)>,
    bare_map_keys: HashMap<(usize, usize), String>,
    closures: HashMap<(usize, usize), ClosureMeta>,
    fn_value_refs: HashMap<(usize, usize), (usize, String)>,
}

fn builtin_functions() -> HashMap<String, FnSig> {
    let mut builtins = HashMap::new();
    builtins.insert(
        "read_file".into(),
        FnSig {
            module_idx: usize::MAX,
            name: "read_file".into(),
            params: vec![("path".into(), ParamMode::Read, Type::Str)],
            return_type: Type::Result(Box::new(Type::Str)),
            is_extern: false,
            is_async: false,
        },
    );
    builtins.insert(
        "write_file".into(),
        FnSig {
            module_idx: usize::MAX,
            name: "write_file".into(),
            params: vec![
                ("path".into(), ParamMode::Read, Type::Str),
                ("content".into(), ParamMode::Read, Type::Str),
            ],
            return_type: Type::Result(Box::new(Type::Bool)),
            is_extern: false,
            is_async: false,
        },
    );
    builtins.insert(
        "args".into(),
        FnSig {
            module_idx: usize::MAX,
            name: "args".into(),
            params: vec![],
            return_type: Type::List(Box::new(Type::Str)),
            is_extern: false,
            is_async: false,
        },
    );
    builtins.insert(
        "env".into(),
        FnSig {
            module_idx: usize::MAX,
            name: "env".into(),
            params: vec![("name".into(), ParamMode::Read, Type::Str)],
            return_type: Type::Result(Box::new(Type::Str)),
            is_extern: false,
            is_async: false,
        },
    );
    builtins.insert(
        "exit".into(),
        FnSig {
            module_idx: usize::MAX,
            name: "exit".into(),
            params: vec![("code".into(), ParamMode::Read, Type::Int)],
            return_type: Type::Void,
            is_extern: false,
            is_async: false,
        },
    );
    for mfn in ["sqrt", "floor", "ceil", "round"] {
        builtins.insert(
            mfn.into(),
            FnSig {
                module_idx: usize::MAX,
                name: mfn.into(),
                params: vec![("x".into(), ParamMode::Read, Type::F64)],
                return_type: Type::F64,
                is_extern: false,
                is_async: false,
            },
        );
    }
    builtins.insert(
        "pow".into(),
        FnSig {
            module_idx: usize::MAX,
            name: "pow".into(),
            params: vec![
                ("base".into(), ParamMode::Read, Type::F64),
                ("exp".into(), ParamMode::Read, Type::F64),
            ],
            return_type: Type::F64,
            is_extern: false,
            is_async: false,
        },
    );
    builtins.insert(
        "sleep_ms".into(),
        FnSig {
            module_idx: usize::MAX,
            name: "sleep_ms".into(),
            params: vec![("ms".into(), ParamMode::Read, Type::Int)],
            return_type: Type::Void,
            is_extern: false,
            is_async: false,
        },
    );
    builtins.insert(
        "tcp_listen".into(),
        FnSig {
            module_idx: usize::MAX,
            name: "tcp_listen".into(),
            params: vec![
                ("host".into(), ParamMode::Read, Type::Str),
                ("port".into(), ParamMode::Read, Type::Int),
            ],
            return_type: Type::Result(Box::new(Type::Int)),
            is_extern: false,
            is_async: false,
        },
    );
    builtins.insert(
        "tcp_local_port".into(),
        FnSig {
            module_idx: usize::MAX,
            name: "tcp_local_port".into(),
            params: vec![("fd".into(), ParamMode::Read, Type::Int)],
            return_type: Type::Result(Box::new(Type::Int)),
            is_extern: false,
            is_async: false,
        },
    );
    builtins.insert(
        "tcp_accept".into(),
        FnSig {
            module_idx: usize::MAX,
            name: "tcp_accept".into(),
            params: vec![("fd".into(), ParamMode::Read, Type::Int)],
            return_type: Type::Result(Box::new(Type::Int)),
            is_extern: false,
            is_async: false,
        },
    );
    builtins.insert(
        "tcp_connect".into(),
        FnSig {
            module_idx: usize::MAX,
            name: "tcp_connect".into(),
            params: vec![
                ("host".into(), ParamMode::Read, Type::Str),
                ("port".into(), ParamMode::Read, Type::Int),
            ],
            return_type: Type::Result(Box::new(Type::Int)),
            is_extern: false,
            is_async: false,
        },
    );
    builtins.insert(
        "tcp_send".into(),
        FnSig {
            module_idx: usize::MAX,
            name: "tcp_send".into(),
            params: vec![
                ("fd".into(), ParamMode::Read, Type::Int),
                ("data".into(), ParamMode::Read, Type::Str),
            ],
            return_type: Type::Result(Box::new(Type::Int)),
            is_extern: false,
            is_async: false,
        },
    );
    builtins.insert(
        "tcp_recv".into(),
        FnSig {
            module_idx: usize::MAX,
            name: "tcp_recv".into(),
            params: vec![
                ("fd".into(), ParamMode::Read, Type::Int),
                ("max_bytes".into(), ParamMode::Read, Type::Int),
            ],
            return_type: Type::Result(Box::new(Type::Str)),
            is_extern: false,
            is_async: false,
        },
    );
    builtins.insert(
        "tcp_close".into(),
        FnSig {
            module_idx: usize::MAX,
            name: "tcp_close".into(),
            params: vec![("fd".into(), ParamMode::Read, Type::Int)],
            return_type: Type::Void,
            is_extern: false,
            is_async: false,
        },
    );
    builtins
}

impl<'a> Checker<'a> {
    /// Single-file check entry point (used for `elang check` and inline source tests).
    pub fn check(program: &Program) -> Result<CheckedProject, TypeError> {
        let m = LoadedModule {
            idx: 0,
            path: std::path::PathBuf::from("<input>"),
            c_prefix: String::new(),
            source_hash: 0,
            program: program.clone(),
            imports: HashMap::new(),
            is_entry: true,
        };
        let graph = ProjectGraph {
            modules: vec![m],
            entry_idx: 0,
        };
        Self::check_project(&graph).map_err(|(_, e)| e)
    }

    pub fn check_project(graph: &ProjectGraph) -> Result<CheckedProject, (usize, TypeError)> {
        let builtins = builtin_functions();
        let mut mono = MonoState {
            generic_structs: HashMap::new(),
            generic_enums: HashMap::new(),
            generic_fns: HashMap::new(),
            all_structs: HashMap::new(),
            all_enums: HashMap::new(),
            all_traits: HashMap::new(),
            all_functions: HashMap::new(),
            instantiated_structs: HashMap::new(),
            instantiated_enums: HashMap::new(),
            instantiated_fns: HashMap::new(),
            struct_origins: HashMap::new(),
            enum_origins: HashMap::new(),
            pending_structs: Vec::new(),
            pending_fns: Vec::new(),
            mono_programs: graph.modules.iter().map(|m| m.program.clone()).collect(),
            module_imports: graph.modules.iter().map(|m| m.imports.clone()).collect(),
            next_inst_id: 0,
        };

        // Pass 1: register struct, enum, and trait names per module (including generic templates)
        for m in &graph.modules {
            for item in &m.program.items {
                match item {
                    TopItem::Struct(s) => {
                        let key = (m.idx, s.name.clone());
                        if mono.all_structs.contains_key(&key)
                            || mono.all_enums.contains_key(&key)
                            || mono.all_traits.contains_key(&key)
                            || mono.generic_structs.contains_key(&key)
                            || mono.generic_enums.contains_key(&key)
                        {
                            return Err((
                                m.idx,
                                TypeError {
                                    message: format!("duplicate type '{}'", s.name),
                                    span: s.span,
                                },
                            ));
                        }
                        if !s.type_params.is_empty() {
                            mono.generic_structs.insert(key, s.clone());
                        } else {
                            mono.all_structs.insert(
                                key,
                                StructInfo {
                                    module_idx: m.idx,
                                    name: s.name.clone(),
                                    traits: Vec::new(),
                                    fields: Vec::new(),
                                    methods: Vec::new(),
                                },
                            );
                        }
                    }
                    TopItem::Enum(e) => {
                        let key = (m.idx, e.name.clone());
                        if mono.all_structs.contains_key(&key)
                            || mono.all_enums.contains_key(&key)
                            || mono.all_traits.contains_key(&key)
                            || mono.generic_structs.contains_key(&key)
                            || mono.generic_enums.contains_key(&key)
                        {
                            return Err((
                                m.idx,
                                TypeError {
                                    message: format!("duplicate type '{}'", e.name),
                                    span: e.span,
                                },
                            ));
                        }
                        if e.variants.is_empty() {
                            return Err((
                                m.idx,
                                TypeError {
                                    message: format!(
                                        "enum '{}' must have at least one variant",
                                        e.name
                                    ),
                                    span: e.span,
                                },
                            ));
                        }
                        if !e.type_params.is_empty() {
                            mono.generic_enums.insert(key, e.clone());
                        } else {
                            mono.all_enums.insert(
                                key,
                                EnumInfo {
                                    module_idx: m.idx,
                                    name: e.name.clone(),
                                    variants: Vec::new(),
                                },
                            );
                        }
                    }
                    TopItem::Trait(t) => {
                        let key = (m.idx, t.name.clone());
                        if mono.all_structs.contains_key(&key)
                            || mono.all_enums.contains_key(&key)
                            || mono.all_traits.contains_key(&key)
                            || mono.generic_structs.contains_key(&key)
                            || mono.generic_enums.contains_key(&key)
                        {
                            return Err((
                                m.idx,
                                TypeError {
                                    message: format!("duplicate type '{}'", t.name),
                                    span: t.span,
                                },
                            ));
                        }
                        mono.all_traits.insert(
                            key,
                            TraitInfo {
                                module_idx: m.idx,
                                name: t.name.clone(),
                                methods: Vec::new(),
                            },
                        );
                    }
                    _ => {}
                }
            }
        }

        // Pass 2a: resolve trait method signatures
        for m in &graph.modules {
            for item in &m.program.items {
                if let TopItem::Trait(t) = item {
                    let mut methods: Vec<MethodSig> = Vec::new();
                    for ms in &t.methods {
                        if methods.iter().any(|x| x.name == ms.name) {
                            return Err((
                                m.idx,
                                TypeError {
                                    message: format!(
                                        "duplicate method '{}' in trait '{}'",
                                        ms.name, t.name
                                    ),
                                    span: ms.span,
                                },
                            ));
                        }
                        let mut params = Vec::new();
                        for p in &ms.params {
                            if p.name == "self" {
                                return Err((
                                    m.idx,
                                    TypeError {
                                        message: "duplicate 'self' parameter".into(),
                                        span: p.span,
                                    },
                                ));
                            }
                            let pty =
                                resolve_type_for_module(&p.ty, p.span, m.idx, &m.imports, &mut mono)
                                    .map_err(|e| (m.idx, e))?;
                            ensure_no_trait(&pty, p.span).map_err(|e| (m.idx, e))?;
                            params.push((p.name.clone(), p.mode, pty));
                        }
                        let return_type = match &ms.return_type {
                            Some(rt) => {
                                let t = resolve_type_for_module(
                                    rt,
                                    ms.span,
                                    m.idx,
                                    &m.imports,
                                    &mut mono,
                                )
                                .map_err(|e| (m.idx, e))?;
                                ensure_no_trait(&t, ms.span).map_err(|e| (m.idx, e))?;
                                t
                            }
                            None => Type::Void,
                        };
                        methods.push(MethodSig {
                            name: ms.name.clone(),
                            self_mode: ms.self_mode,
                            params,
                            return_type,
                        });
                    }
                    mono.all_traits.get_mut(&(m.idx, t.name.clone())).unwrap().methods = methods;
                }
            }
        }

        // Pass 2b: resolve concrete struct traits/fields/methods and concrete enum variants
        for m in &graph.modules {
            for item in &m.program.items {
                match item {
                    TopItem::Struct(s) if s.type_params.is_empty() => {
                        let sinfo = mono.resolve_struct_decl(m.idx, s)?;
                        mono.all_structs.insert((m.idx, s.name.clone()), sinfo);
                    }
                    TopItem::Enum(e) if e.type_params.is_empty() => {
                        let einfo = mono.resolve_enum_decl(m.idx, e)?;
                        mono.all_enums.insert((m.idx, e.name.clone()), einfo);
                    }
                    _ => {}
                }
            }
        }

        // Pass 3: collect function & extern signatures + check entry point rules
        let mut module_has_main = vec![false; graph.modules.len()];
        for m in &graph.modules {
            let mut has_top_stmts = false;
            for item in &m.program.items {
                match item {
                    TopItem::Fn(f) => {
                        if f.name == "main" {
                            if f.is_async {
                                return Err((
                                    m.idx,
                                    TypeError {
                                        message: "'fn main' cannot be marked 'async'".into(),
                                        span: f.span,
                                    },
                                ));
                            }
                            if !m.is_entry {
                                return Err((
                                    m.idx,
                                    TypeError {
                                        message: "only the entry file may define 'fn main'".into(),
                                        span: f.span,
                                    },
                                ));
                            }
                            if !f.type_params.is_empty() {
                                return Err((
                                    m.idx,
                                    TypeError {
                                        message: "'fn main' cannot have generic type parameters".into(),
                                        span: f.span,
                                    },
                                ));
                            }
                            module_has_main[m.idx] = true;
                        }
                        let key = (m.idx, f.name.clone());
                        if mono.all_functions.contains_key(&key)
                            || mono.generic_fns.contains_key(&key)
                            || builtins.contains_key(&f.name)
                            || f.name == "ask"
                            || f.name == "ptr_of"
                            || f.name == "null_ptr"
                            || f.name == "abs"
                            || f.name == "min"
                            || f.name == "max"
                        {
                            return Err((
                                m.idx,
                                TypeError {
                                    message: format!("duplicate function '{}'", f.name),
                                    span: f.span,
                                },
                            ));
                        }
                        if !f.type_params.is_empty() {
                            mono.generic_fns.insert(key, f.clone());
                        } else {
                            let sig = mono.resolve_fn_sig(m.idx, f)?;
                            mono.all_functions.insert(key, sig);
                        }
                    }
                    TopItem::ExternFn(ef) => {
                        let key = (m.idx, ef.name.clone());
                        if mono.all_functions.contains_key(&key)
                            || mono.generic_fns.contains_key(&key)
                            || builtins.contains_key(&ef.name)
                        {
                            return Err((
                                m.idx,
                                TypeError {
                                    message: format!("duplicate function '{}'", ef.name),
                                    span: ef.span,
                                },
                            ));
                        }
                        let mut params = Vec::new();
                        for p in &ef.params {
                            let ty = resolve_type_for_module(
                                &p.ty,
                                p.span,
                                m.idx,
                                &m.imports,
                                &mut mono,
                            )
                            .map_err(|e| (m.idx, e))?;
                            ensure_no_trait(&ty, p.span).map_err(|e| (m.idx, e))?;
                            params.push((p.name.clone(), p.mode, ty));
                        }
                        let return_type = match &ef.return_type {
                            Some(t) => {
                                let rt = resolve_type_for_module(
                                    t,
                                    ef.span,
                                    m.idx,
                                    &m.imports,
                                    &mut mono,
                                )
                                .map_err(|e| (m.idx, e))?;
                                ensure_no_trait(&rt, ef.span).map_err(|e| (m.idx, e))?;
                                rt
                            }
                            None => Type::Void,
                        };
                        mono.all_functions.insert(
                            key,
                            FnSig {
                                module_idx: m.idx,
                                name: ef.name.clone(),
                                params,
                                return_type,
                                is_extern: true,
                                is_async: false,
                            },
                        );
                    }
                    TopItem::Stmt(s) => {
                        if !m.is_entry {
                            return Err((
                                m.idx,
                                TypeError {
                                    message: "imported module files cannot contain top-level statements; put code inside 'fn ... end'".into(),
                                    span: stmt_span(s),
                                },
                            ));
                        }
                        has_top_stmts = true;
                    }
                    TopItem::Struct(_)
                    | TopItem::Enum(_)
                    | TopItem::Trait(_)
                    | TopItem::Test(_)
                    | TopItem::Use(_) => {}
                }
            }

            if module_has_main[m.idx] && has_top_stmts {
                return Err((
                    m.idx,
                    TypeError {
                        message: "cannot mix top-level statements with 'fn main'; use only one entry point".into(),
                        span: Span::new(1, 1),
                    },
                ));
            }
        }

        // Pass 4: type-check each module's concrete bodies
        let mut checked_modules = Vec::with_capacity(graph.modules.len());
        for m in &graph.modules {
            let mut checker = Checker {
                module_idx: m.idx,
                imports: &m.imports,
                mono: &mut mono,
                builtins: &builtins,
                scopes: vec![HashMap::new()],
                current_return: None,
                unsafe_depth: 0,
                arena_depth: 0,
                loop_depth: 0,
                loop_borrowed_collections: Vec::new(),
                active_lambdas: Vec::new(),
                expr_types: HashMap::new(),
                var_types: HashMap::new(),
                module_calls: HashMap::new(),
                enum_variants: HashMap::new(),
                struct_method_calls: HashMap::new(),
                trait_method_calls: HashMap::new(),
                spawn_targets: HashMap::new(),
                struct_lit_targets: HashMap::new(),
                bare_map_keys: HashMap::new(),
                closures: HashMap::new(),
                fn_value_refs: HashMap::new(),
            };

            let mut local_fns = HashMap::new();
            for item in &m.program.items {
                if let TopItem::Struct(s) = item {
                    if s.type_params.is_empty() {
                        checker.check_struct_methods(s).map_err(|e| (m.idx, e))?;
                    }
                } else if let TopItem::Fn(f) = item {
                    if f.type_params.is_empty() {
                        checker.check_fn(f).map_err(|e| (m.idx, e))?;
                        let sig = checker
                            .mono
                            .all_functions
                            .get(&(m.idx, f.name.clone()))
                            .unwrap()
                            .clone();
                        local_fns.insert(f.name.clone(), sig);
                    }
                } else if let TopItem::ExternFn(ef) = item {
                    let sig = checker
                        .mono
                        .all_functions
                        .get(&(m.idx, ef.name.clone()))
                        .unwrap()
                        .clone();
                    local_fns.insert(ef.name.clone(), sig);
                } else if let TopItem::Test(t) = item {
                    checker.current_return = None;
                    checker.push_scope();
                    let prev_loop_depth = checker.loop_depth;
                    checker.loop_depth = 0;
                    for s in &t.body {
                        checker.check_stmt(s).map_err(|e| (m.idx, e))?;
                    }
                    checker.loop_depth = prev_loop_depth;
                    checker.pop_scope();
                }
            }

            if m.is_entry && !module_has_main[m.idx] {
                checker.current_return = Some(Type::Void);
                for item in &m.program.items {
                    if let TopItem::Stmt(s) = item {
                        checker.check_stmt(s).map_err(|e| (m.idx, e))?;
                    }
                }
                checker.current_return = None;
            }

            checked_modules.push(CheckedModule {
                module_idx: m.idx,
                c_prefix: m.c_prefix.clone(),
                is_entry: m.is_entry,
                has_explicit_main: module_has_main[m.idx],
                imports: m.imports.clone(),
                functions: local_fns,
                expr_types: checker.expr_types,
                var_types: checker.var_types,
                module_calls: checker.module_calls,
                enum_variants: checker.enum_variants,
                struct_method_calls: checker.struct_method_calls,
                trait_method_calls: checker.trait_method_calls,
                spawn_targets: checker.spawn_targets,
                struct_lit_targets: checker.struct_lit_targets,
                bare_map_keys: checker.bare_map_keys,
                closures: checker.closures,
                fn_value_refs: checker.fn_value_refs,
                iface_hash: 0,
            });
        }

        // Pass 4b: check concrete monomorphized struct methods and function bodies until fixpoint
        while !mono.pending_structs.is_empty() || !mono.pending_fns.is_empty() {
            let pending_structs = std::mem::take(&mut mono.pending_structs);
            for (mod_idx, sdecl) in pending_structs {
                let imports = &graph.modules[mod_idx].imports;
                let mut checker = Checker {
                    module_idx: mod_idx,
                    imports,
                    mono: &mut mono,
                    builtins: &builtins,
                    scopes: vec![HashMap::new()],
                    current_return: None,
                    unsafe_depth: 0,
                    arena_depth: 0,
                    loop_depth: 0,
                    loop_borrowed_collections: Vec::new(),
                    active_lambdas: Vec::new(),
                    expr_types: HashMap::new(),
                    var_types: HashMap::new(),
                    module_calls: HashMap::new(),
                    enum_variants: HashMap::new(),
                    struct_method_calls: HashMap::new(),
                    trait_method_calls: HashMap::new(),
                    spawn_targets: HashMap::new(),
                    struct_lit_targets: HashMap::new(),
                    bare_map_keys: HashMap::new(),
                    closures: HashMap::new(),
                    fn_value_refs: HashMap::new(),
                };
                checker
                    .check_struct_methods(&sdecl)
                    .map_err(|e| (mod_idx, e))?;
                let cm = &mut checked_modules[mod_idx];
                cm.expr_types.extend(checker.expr_types);
                cm.var_types.extend(checker.var_types);
                cm.module_calls.extend(checker.module_calls);
                cm.enum_variants.extend(checker.enum_variants);
                cm.struct_method_calls.extend(checker.struct_method_calls);
                cm.trait_method_calls.extend(checker.trait_method_calls);
                cm.spawn_targets.extend(checker.spawn_targets);
                cm.struct_lit_targets.extend(checker.struct_lit_targets);
                cm.bare_map_keys.extend(checker.bare_map_keys);
                cm.closures.extend(checker.closures);
                cm.fn_value_refs.extend(checker.fn_value_refs);
            }

            let pending_fns = std::mem::take(&mut mono.pending_fns);
            for (mod_idx, fdecl) in pending_fns {
                let imports = &graph.modules[mod_idx].imports;
                let mut checker = Checker {
                    module_idx: mod_idx,
                    imports,
                    mono: &mut mono,
                    builtins: &builtins,
                    scopes: vec![HashMap::new()],
                    current_return: None,
                    unsafe_depth: 0,
                    arena_depth: 0,
                    loop_depth: 0,
                    loop_borrowed_collections: Vec::new(),
                    active_lambdas: Vec::new(),
                    expr_types: HashMap::new(),
                    var_types: HashMap::new(),
                    module_calls: HashMap::new(),
                    enum_variants: HashMap::new(),
                    struct_method_calls: HashMap::new(),
                    trait_method_calls: HashMap::new(),
                    spawn_targets: HashMap::new(),
                    struct_lit_targets: HashMap::new(),
                    bare_map_keys: HashMap::new(),
                    closures: HashMap::new(),
                    fn_value_refs: HashMap::new(),
                };
                checker.check_fn(&fdecl).map_err(|e| (mod_idx, e))?;
                let sig = checker
                    .mono
                    .all_functions
                    .get(&(mod_idx, fdecl.name.clone()))
                    .unwrap()
                    .clone();
                let cm = &mut checked_modules[mod_idx];
                cm.functions.insert(fdecl.name.clone(), sig);
                cm.expr_types.extend(checker.expr_types);
                cm.var_types.extend(checker.var_types);
                cm.module_calls.extend(checker.module_calls);
                cm.enum_variants.extend(checker.enum_variants);
                cm.struct_method_calls.extend(checker.struct_method_calls);
                cm.trait_method_calls.extend(checker.trait_method_calls);
                cm.spawn_targets.extend(checker.spawn_targets);
                cm.struct_lit_targets.extend(checker.struct_lit_targets);
                cm.bare_map_keys.extend(checker.bare_map_keys);
                cm.closures.extend(checker.closures);
                cm.fn_value_refs.extend(checker.fn_value_refs);
            }
        }

        for cm in &mut checked_modules {
            cm.iface_hash = compute_iface_hash(
                cm.module_idx,
                &mono.all_structs,
                &mono.all_enums,
                &mono.all_traits,
                &cm.functions,
            );
        }

        let all_module_prefixes = graph.modules.iter().map(|m| m.c_prefix.clone()).collect();
        Ok(CheckedProject {
            modules: checked_modules,
            programs: mono.mono_programs,
            entry_idx: graph.entry_idx,
            all_structs: mono.all_structs,
            all_enums: mono.all_enums,
            all_traits: mono.all_traits,
            all_module_prefixes,
        })
    }

    fn resolve_type(&mut self, te: &TypeExpr, span: Span) -> Result<Type, TypeError> {
        resolve_type_for_module(te, span, self.module_idx, self.imports, self.mono)
    }

    fn push_scope(&mut self) {
        self.scopes.push(HashMap::new());
    }

    fn pop_scope(&mut self) {
        self.scopes.pop();
    }

    fn lookup_var(&self, name: &str) -> Option<&VarInfo> {
        for scope in self.scopes.iter().rev() {
            if let Some(info) = scope.get(name) {
                return Some(info);
            }
        }
        None
    }

    fn lookup_var_with_depth(&self, name: &str) -> Option<(usize, &VarInfo)> {
        for (idx, scope) in self.scopes.iter().enumerate().rev() {
            if let Some(info) = scope.get(name) {
                return Some((idx, info));
            }
        }
        None
    }

    fn record_lambda_capture(&mut self, name: &str, scope_idx: usize, info: &VarInfo, span: Span) -> Result<(), TypeError> {
        for lam in &mut self.active_lambdas {
            if scope_idx < lam.outer_scope_top {
                if info.moved {
                    return Err(TypeError {
                        message: format!("use of moved variable '{}'", name),
                        span,
                    });
                }
                if matches!(info.ty, Type::Arena | Type::Bytes) {
                    return Err(TypeError {
                        message: format!(
                            "cannot capture '{}' ('{}') inside a closure",
                            name,
                            info.ty.display_name()
                        ),
                        span,
                    });
                }
                if lam.seen.insert(name.to_string()) {
                    lam.captures.push((name.to_string(), info.ty.clone()));
                }
            }
        }
        Ok(())
    }

    fn lookup_var_mut(&mut self, name: &str) -> Option<&mut VarInfo> {
        for scope in self.scopes.iter_mut().rev() {
            if let Some(info) = scope.get_mut(name) {
                return Some(info);
            }
        }
        None
    }

    fn check_struct_methods(&mut self, s: &StructDecl) -> Result<(), TypeError> {
        let sinfo = self
            .mono
            .all_structs
            .get(&(self.module_idx, s.name.clone()))
            .unwrap()
            .clone();
        let self_ty = Type::Struct {
            module_idx: self.module_idx,
            name: s.name.clone(),
        };
        for (mdecl, msig) in s.methods.iter().zip(sinfo.methods.iter()) {
            self.current_return = Some(msig.return_type.clone());
            self.push_scope();
            let depth = self.scopes.len() - 1;
            self.scopes.last_mut().unwrap().insert(
                "self".into(),
                VarInfo {
                    ty: self_ty.clone(),
                    param_mode: Some(msig.self_mode),
                    moved: false,
                    scope_depth: depth,
                    arena_depth: None,
                    arena_gen: 0,
                    arena_source: None,
                },
            );
            for (pname, pmode, pty) in &msig.params {
                if self.imports.contains_key(pname) {
                    self.pop_scope();
                    self.current_return = None;
                    return Err(TypeError {
                        message: format!(
                            "parameter '{}' shadows imported module '{}'",
                            pname, pname
                        ),
                        span: mdecl.span,
                    });
                }
                self.scopes.last_mut().unwrap().insert(
                    pname.clone(),
                    VarInfo {
                        ty: pty.clone(),
                        param_mode: Some(*pmode),
                        moved: false,
                        scope_depth: depth,
                        arena_depth: None,
                        arena_gen: 0,
                        arena_source: None,
                    },
                );
            }
            let prev_loop_depth = self.loop_depth;
            self.loop_depth = 0;
            let mut guaranteed_return = false;
            for stmt in &mdecl.body {
                if self.check_stmt(stmt)? {
                    guaranteed_return = true;
                }
            }
            self.loop_depth = prev_loop_depth;
            if msig.return_type != Type::Void && !guaranteed_return {
                self.pop_scope();
                self.current_return = None;
                return Err(TypeError {
                    message: format!(
                        "method '{}.{}' must return a '{}' on all paths",
                        s.name,
                        mdecl.name,
                        msig.return_type.display_name()
                    ),
                    span: mdecl.span,
                });
            }
            self.pop_scope();
            self.current_return = None;
        }
        Ok(())
    }

    fn check_fn(&mut self, f: &FnDecl) -> Result<(), TypeError> {
        let sig = self
            .mono
            .all_functions
            .get(&(self.module_idx, f.name.clone()))
            .unwrap()
            .clone();
        self.current_return = Some(sig.return_type.clone());
        self.push_scope();
        let depth = self.scopes.len() - 1;
        for (name, mode, ty) in &sig.params {
            if self.imports.contains_key(name) {
                return Err(TypeError {
                    message: format!("parameter '{}' shadows imported module '{}'", name, name),
                    span: f.span,
                });
            }
            self.scopes.last_mut().unwrap().insert(
                name.clone(),
                VarInfo {
                    ty: ty.clone(),
                    param_mode: Some(*mode),
                    moved: false,
                    scope_depth: depth,
                    arena_depth: None,
                    arena_gen: 0,
                    arena_source: None,
                },
            );
        }

        let prev_loop_depth = self.loop_depth;
        self.loop_depth = 0;
        let mut guaranteed_return = false;
        for stmt in &f.body {
            if self.check_stmt(stmt)? {
                guaranteed_return = true;
            }
        }
        self.loop_depth = prev_loop_depth;

        if sig.return_type != Type::Void && !guaranteed_return {
            return Err(TypeError {
                message: format!(
                    "function '{}' must return a '{}' on all paths",
                    f.name,
                    sig.return_type.display_name()
                ),
                span: f.span,
            });
        }

        self.pop_scope();
        self.current_return = None;
        Ok(())
    }

    fn check_stmt(&mut self, stmt: &Stmt) -> Result<bool, TypeError> {
        match stmt {
            Stmt::Let {
                name,
                ty,
                value,
                span,
            } => {
                if self.imports.contains_key(name) {
                    return Err(TypeError {
                        message: format!("variable '{}' shadows imported module '{}'", name, name),
                        span: *span,
                    });
                }
                let expected = match ty {
                    Some(te) => {
                        let t = self.resolve_type(te, *span)?;
                        ensure_no_trait(&t, *span)?;
                        Some(t)
                    }
                    None => None,
                };
                let val_ty = self.check_expr(value, expected.as_ref())?;
                if val_ty == Type::Void {
                    return Err(TypeError {
                        message: "cannot bind void value to variable".into(),
                        span: *span,
                    });
                }
                let final_ty = if let Some(exp) = expected {
                    if !self.types_compatible(&exp, &val_ty, value) {
                        return Err(TypeError {
                            message: format!(
                                "cannot assign '{}' to variable '{}' of type '{}'",
                                val_ty.display_name(),
                                name,
                                exp.display_name()
                            ),
                            span: *span,
                        });
                    }
                    exp
                } else {
                    val_ty
                };

                self.consume_if_owned_ident(value, &final_ty)?;

                let arena_origin = self.expr_arena_origin(value);
                let arena_source = self.expr_arena_source(value);
                let scope_depth = self.scopes.len() - 1;
                self.var_types.insert((span.line, span.col), final_ty.clone());
                self.scopes.last_mut().unwrap().insert(
                    name.clone(),
                    VarInfo {
                        ty: final_ty,
                        param_mode: None,
                        moved: false,
                        scope_depth,
                        arena_depth: arena_origin,
                        arena_gen: 0,
                        arena_source,
                    },
                );
                Ok(false)
            }
            Stmt::Set {
                target,
                value,
                span,
            } => {
                let (target_ty, root_var, is_arena_bytes_elem) =
                    self.check_assign_target(target, *span)?;
                let val_ty = self.check_expr(value, Some(&target_ty))?;
                if !self.types_compatible(&target_ty, &val_ty, value) {
                    return Err(TypeError {
                        message: format!(
                            "cannot assign '{}' to target of type '{}'",
                            val_ty.display_name(),
                            target_ty.display_name()
                        ),
                        span: *span,
                    });
                }
                if !is_arena_bytes_elem {
                    if let Some(root_name) = &root_var {
                        let root_arena = self.lookup_var(root_name).and_then(|v| v.arena_depth);
                        let val_arena = self.expr_arena_origin(value);
                        if let Some(va) = val_arena {
                            let target_scope =
                                self.lookup_var(root_name).map(|v| v.scope_depth).unwrap_or(0);
                            if va > target_scope || (root_arena != Some(va) && target_ty == Type::Bytes)
                            {
                                return Err(TypeError {
                                    message: "arena-allocated bytes cannot escape their arena block".into(),
                                    span: *span,
                                });
                            }
                        }
                    }
                }
                self.consume_if_owned_ident(value, &target_ty)?;
                Ok(false)
            }
            Stmt::Write {
                values,
                newline,
                span,
            } => {
                for value in values {
                    let ty = self.check_expr(value, None)?;
                    if !self.can_print_type(&ty) {
                        let kw = if *newline { "writeln" } else { "write" };
                        return Err(TypeError {
                            message: format!(
                                "'{}' cannot print type '{}' directly",
                                kw,
                                ty.display_name()
                            ),
                            span: *span,
                        });
                    }
                }
                Ok(false)
            }
            Stmt::If {
                cond,
                then_body,
                else_body,
                span,
            } => {
                let cty = self.check_expr(cond, Some(&Type::Bool))?;
                if cty != Type::Bool {
                    return Err(TypeError {
                        message: format!("'if' condition must be bool, found '{}'", cty.display_name()),
                        span: *span,
                    });
                }
                self.push_scope();
                let mut then_ret = false;
                for s in then_body {
                    if self.check_stmt(s)? {
                        then_ret = true;
                    }
                }
                self.pop_scope();

                let mut else_ret = false;
                if !else_body.is_empty() {
                    self.push_scope();
                    for s in else_body {
                        if self.check_stmt(s)? {
                            else_ret = true;
                        }
                    }
                    self.pop_scope();
                }
                Ok(then_ret && else_ret)
            }
            Stmt::Match {
                expr,
                cases,
                else_body,
                span,
            } => {
                let ety = self.check_expr(expr, None)?;
                let (emod, ename) = match ety {
                    Type::Enum { module_idx, name } => (module_idx, name),
                    other => {
                        return Err(TypeError {
                            message: format!(
                                "'match' requires an enum value, found '{}'",
                                other.display_name()
                            ),
                            span: *span,
                        });
                    }
                };
                let einfo = self.mono.all_enums.get(&(emod, ename.clone())).unwrap().clone();
                let enum_origin = self.mono.enum_origins.get(&(emod, ename.clone())).cloned();
                let mut seen: HashSet<String> = HashSet::new();
                let mut all_return = true;

                for c in cases {
                    let target_mod = if let Some(alias) = &c.module {
                        *self.imports.get(alias).ok_or_else(|| TypeError {
                            message: format!("unknown module '{}'", alias),
                            span: c.span,
                        })?
                    } else {
                        self.module_idx
                    };
                    let direct_match =
                        target_mod == emod && c.enum_name == ename && c.type_args.is_empty();
                    let generic_match = match &enum_origin {
                        Some((omod, obase, _)) if target_mod == *omod && c.enum_name == *obase => {
                            if c.type_args.is_empty() {
                                true
                            } else {
                                let mut rargs = Vec::with_capacity(c.type_args.len());
                                for ta in &c.type_args {
                                    rargs.push(self.resolve_type(ta, c.span)?);
                                }
                                let inst = self.mono.instantiate_enum(
                                    *omod,
                                    obase,
                                    rargs,
                                    c.span,
                                )?;
                                inst == ename
                            }
                        }
                        _ => false,
                    };
                    if !direct_match && !generic_match {
                        return Err(TypeError {
                            message: format!(
                                "case '{}.{}' does not match enum '{}'",
                                c.enum_name, c.variant, ename
                            ),
                            span: c.span,
                        });
                    }

                    let vinfo = einfo
                        .variants
                        .iter()
                        .find(|v| v.name == c.variant)
                        .ok_or_else(|| TypeError {
                            message: format!("enum '{}' has no variant '{}'", ename, c.variant),
                            span: c.span,
                        })?;

                    if !seen.insert(c.variant.clone()) {
                        return Err(TypeError {
                            message: format!("duplicate case '{}.{}' in match", ename, c.variant),
                            span: c.span,
                        });
                    }

                    if c.bindings.len() != vinfo.fields.len() {
                        return Err(TypeError {
                            message: format!(
                                "variant '{}.{}' has {} field(s), got {} binding(s)",
                                ename,
                                c.variant,
                                vinfo.fields.len(),
                                c.bindings.len()
                            ),
                            span: c.span,
                        });
                    }

                    self.push_scope();
                    let depth = self.scopes.len() - 1;
                    let mut bound_names: HashSet<String> = HashSet::new();
                    for ((bname, bspan), (_, fty)) in c.bindings.iter().zip(vinfo.fields.iter()) {
                        if !bound_names.insert(bname.clone()) {
                            self.pop_scope();
                            return Err(TypeError {
                                message: format!("duplicate binding name '{}' in case", bname),
                                span: *bspan,
                            });
                        }
                        self.var_types.insert((bspan.line, bspan.col), fty.clone());
                        self.scopes.last_mut().unwrap().insert(
                            bname.clone(),
                            VarInfo {
                                ty: fty.clone(),
                                param_mode: Some(ParamMode::Read),
                                moved: false,
                                scope_depth: depth,
                                arena_depth: None,
                                arena_gen: 0,
                                arena_source: None,
                            },
                        );
                    }
                    let mut case_ret = false;
                    for s in &c.body {
                        if self.check_stmt(s)? {
                            case_ret = true;
                        }
                    }
                    self.pop_scope();
                    if !case_ret {
                        all_return = false;
                    }
                }

                let missing: Vec<&str> = einfo
                    .variants
                    .iter()
                    .filter(|v| !seen.contains(&v.name))
                    .map(|v| v.name.as_str())
                    .collect();

                if else_body.is_empty() {
                    if !missing.is_empty() {
                        return Err(TypeError {
                            message: format!(
                                "non-exhaustive 'match' on '{}': missing case(s): {} (or add 'else')",
                                ename,
                                missing.join(", ")
                            ),
                            span: *span,
                        });
                    }
                    Ok(all_return)
                } else {
                    if missing.is_empty() {
                        return Err(TypeError {
                            message: format!(
                                "unreachable 'else' in 'match': all variants of '{}' are already covered",
                                ename
                            ),
                            span: *span,
                        });
                    }
                    self.push_scope();
                    let mut else_ret = false;
                    for s in else_body {
                        if self.check_stmt(s)? {
                            else_ret = true;
                        }
                    }
                    self.pop_scope();
                    Ok(all_return && else_ret)
                }
            }
            Stmt::RepeatWhile { cond, body, span } => {
                let cty = self.check_expr(cond, Some(&Type::Bool))?;
                if cty != Type::Bool {
                    return Err(TypeError {
                        message: format!(
                            "'repeat' condition must be bool, found '{}'",
                            cty.display_name()
                        ),
                        span: *span,
                    });
                }
                self.push_scope();
                self.loop_depth += 1;
                for s in body {
                    self.check_stmt(s)?;
                }
                self.loop_depth -= 1;
                self.pop_scope();
                Ok(false)
            }
            Stmt::RepeatIn {
                var,
                val_var,
                iter,
                body,
                span,
            } => {
                let iter_ty = self.check_expr(iter, None)?;
                let borrowed_coll_root = match &iter_ty {
                    Type::Map(_, _) => Self::root_ident(iter).map(|n| (n, "map")),
                    Type::List(_) => Self::root_ident(iter).map(|n| (n, "list")),
                    _ => None,
                };
                let (item_ty, val_ty_opt) = if val_var.is_some() {
                    match iter_ty {
                        Type::Map(k_ty, v_ty) => (*k_ty, Some(*v_ty)),
                        other => {
                            return Err(TypeError {
                                message: format!(
                                    "cannot loop with key, value over '{}' (expected map)",
                                    other.display_name()
                                ),
                                span: *span,
                            });
                        }
                    }
                } else {
                    let t = match iter_ty {
                        Type::Range => Type::Int,
                        Type::List(inner) | Type::Array(inner, _) => *inner,
                        Type::Map(k_ty, _) => *k_ty,
                        Type::Chan(inner) => *inner,
                        other => {
                            return Err(TypeError {
                                message: format!(
                                    "cannot loop over '{}' (expected range like 0..10, list, array, map, or Chan)",
                                    other.display_name()
                                ),
                                span: *span,
                            });
                        }
                    };
                    (t, None)
                };
                self.push_scope();
                let depth = self.scopes.len() - 1;
                let loop_mode = if matches!(item_ty, Type::Int) && val_ty_opt.is_none() {
                    None
                } else if matches!(
                    self.expr_types.get(&(iter.span.line, iter.span.col)),
                    Some(Type::Chan(_))
                ) {
                    None
                } else {
                    Some(ParamMode::Read)
                };
                self.var_types.insert((span.line, span.col), item_ty.clone());
                self.scopes.last_mut().unwrap().insert(
                    var.clone(),
                    VarInfo {
                        ty: item_ty,
                        param_mode: loop_mode,
                        moved: false,
                        scope_depth: depth,
                        arena_depth: None,
                        arena_gen: 0,
                        arena_source: None,
                    },
                );
                if let (Some(vv), Some(vt)) = (val_var, val_ty_opt) {
                    self.scopes.last_mut().unwrap().insert(
                        vv.clone(),
                        VarInfo {
                            ty: vt,
                            param_mode: Some(ParamMode::Read),
                            moved: false,
                            scope_depth: depth,
                            arena_depth: None,
                            arena_gen: 0,
                            arena_source: None,
                        },
                    );
                }
                self.loop_depth += 1;
                if let Some(ref b) = borrowed_coll_root {
                    self.loop_borrowed_collections.push(b.clone());
                }
                let mut body_res: Result<(), TypeError> = Ok(());
                for s in body {
                    if let Err(e) = self.check_stmt(s) {
                        body_res = Err(e);
                        break;
                    }
                }
                if borrowed_coll_root.is_some() {
                    self.loop_borrowed_collections.pop();
                }
                self.loop_depth -= 1;
                self.pop_scope();
                body_res?;
                Ok(false)
            }
            Stmt::Break { span } => {
                if self.loop_depth == 0 {
                    return Err(TypeError {
                        message: "'break' is only valid inside a 'repeat' loop".into(),
                        span: *span,
                    });
                }
                Ok(false)
            }
            Stmt::Continue { span } => {
                if self.loop_depth == 0 {
                    return Err(TypeError {
                        message: "'continue' is only valid inside a 'repeat' loop".into(),
                        span: *span,
                    });
                }
                Ok(false)
            }
            Stmt::Return { value, span } => {
                if self
                    .active_lambdas
                    .last()
                    .is_some_and(|l| l.infer_ret.is_some())
                {
                    let cur_exp = self
                        .active_lambdas
                        .last()
                        .unwrap()
                        .infer_ret
                        .as_ref()
                        .unwrap()
                        .clone();
                    match (value, cur_exp) {
                        (None, None) => {
                            *self.active_lambdas.last_mut().unwrap().infer_ret.as_mut().unwrap() =
                                Some(Type::Void);
                            return Ok(true);
                        }
                        (None, Some(Type::Void)) => return Ok(true),
                        (None, Some(other)) => {
                            return Err(TypeError {
                                message: format!(
                                    "expected return value of type '{}'",
                                    other.display_name()
                                ),
                                span: *span,
                            });
                        }
                        (Some(_), Some(Type::Void)) => {
                            return Err(TypeError {
                                message: "closure does not declare a return type".into(),
                                span: *span,
                            });
                        }
                        (Some(expr), Some(exp)) => {
                            let got = self.check_expr(expr, Some(&exp))?;
                            if !self.types_compatible(&exp, &got, expr) {
                                return Err(TypeError {
                                    message: format!(
                                        "return type mismatch: expected '{}', found '{}'",
                                        exp.display_name(),
                                        got.display_name()
                                    ),
                                    span: *span,
                                });
                            }
                            if self.expr_arena_origin(expr).is_some() {
                                return Err(TypeError {
                                    message: "cannot return arena-allocated bytes from a closure".into(),
                                    span: *span,
                                });
                            }
                            self.consume_if_owned_ident(expr, &exp)?;
                            return Ok(true);
                        }
                        (Some(expr), None) => {
                            let got = self.check_expr(expr, None)?;
                            if self.expr_arena_origin(expr).is_some() {
                                return Err(TypeError {
                                    message: "cannot return arena-allocated bytes from a closure".into(),
                                    span: *span,
                                });
                            }
                            self.consume_if_owned_ident(expr, &got)?;
                            *self.active_lambdas.last_mut().unwrap().infer_ret.as_mut().unwrap() =
                                Some(got);
                            return Ok(true);
                        }
                    }
                }
                let expected = self.current_return.clone().ok_or_else(|| TypeError {
                    message: "'return' is only valid inside a function".into(),
                    span: *span,
                })?;
                match (value, &expected) {
                    (None, Type::Void) => Ok(true),
                    (None, other) => Err(TypeError {
                        message: format!("expected return value of type '{}'", other.display_name()),
                        span: *span,
                    }),
                    (Some(_), Type::Void) => Err(TypeError {
                        message: "function does not declare a return type".into(),
                        span: *span,
                    }),
                    (Some(expr), exp) => {
                        let got = self.check_expr(expr, Some(exp))?;
                        if !self.types_compatible(exp, &got, expr) {
                            return Err(TypeError {
                                message: format!(
                                    "return type mismatch: expected '{}', found '{}'",
                                    exp.display_name(),
                                    got.display_name()
                                ),
                                span: *span,
                            });
                        }
                        if self.expr_arena_origin(expr).is_some() {
                            return Err(TypeError {
                                message: "cannot return arena-allocated bytes from a function".into(),
                                span: *span,
                            });
                        }
                        self.consume_if_owned_ident(expr, exp)?;
                        Ok(true)
                    }
                }
            }
            Stmt::Arena {
                name,
                size,
                body,
                span,
            } => {
                if let Some(sz_expr) = size {
                    let sz_ty = self.check_expr(sz_expr, Some(&Type::Int))?;
                    if !sz_ty.is_integer() {
                        return Err(TypeError {
                            message: format!(
                                "arena size must be an integer, found '{}'",
                                sz_ty.display_name()
                            ),
                            span: sz_expr.span,
                        });
                    }
                }
                self.arena_depth += 1;
                let a_depth = self.arena_depth;
                self.push_scope();
                let scope_depth = self.scopes.len() - 1;
                self.scopes.last_mut().unwrap().insert(
                    name.clone(),
                    VarInfo {
                        ty: Type::Arena,
                        param_mode: None,
                        moved: false,
                        scope_depth,
                        arena_depth: Some(a_depth),
                        arena_gen: 0,
                        arena_source: None,
                    },
                );
                for s in body {
                    self.check_stmt(s)?;
                }
                self.pop_scope();
                self.arena_depth -= 1;
                let _ = span;
                Ok(false)
            }
            Stmt::Assert { cond, msg, .. } => {
                let cty = self.check_expr(cond, Some(&Type::Bool))?;
                if cty != Type::Bool {
                    return Err(TypeError {
                        message: format!(
                            "'assert' expects 'bool', found '{}'",
                            cty.display_name()
                        ),
                        span: cond.span,
                    });
                }
                if let Some(mexpr) = msg {
                    let mty = self.check_expr(mexpr, Some(&Type::Str))?;
                    if mty != Type::Str {
                        return Err(TypeError {
                            message: format!(
                                "'assert' message must be 'str', found '{}'",
                                mty.display_name()
                            ),
                            span: mexpr.span,
                        });
                    }
                }
                Ok(false)
            }
            Stmt::Unsafe { body, .. } => {
                self.unsafe_depth += 1;
                self.push_scope();
                let mut ret = false;
                for s in body {
                    if self.check_stmt(s)? {
                        ret = true;
                    }
                }
                self.pop_scope();
                self.unsafe_depth -= 1;
                Ok(ret)
            }
            Stmt::Expr { expr, .. } => {
                self.check_expr(expr, None)?;
                Ok(false)
            }
        }
    }

    fn check_assign_target(
        &mut self,
        target: &AssignTarget,
        span: Span,
    ) -> Result<(Type, Option<String>, bool), TypeError> {
        match target {
            AssignTarget::Var(name) => {
                let (scope_idx, info) = self
                    .lookup_var_with_depth(name)
                    .map(|(idx, v)| (idx, v.clone()))
                    .ok_or_else(|| TypeError {
                        message: format!("unknown variable '{}'", name),
                        span,
                    })?;
                if self
                    .active_lambdas
                    .last()
                    .is_some_and(|l| scope_idx < l.outer_scope_top)
                {
                    return Err(TypeError {
                        message: format!(
                            "cannot modify captured variable '{}' inside a closure",
                            name
                        ),
                        span,
                    });
                }
                if info.moved {
                    return Err(TypeError {
                        message: format!("cannot assign to moved variable '{}'", name),
                        span,
                    });
                }
                if info.param_mode == Some(ParamMode::Read) {
                    return Err(TypeError {
                        message: format!("cannot mutate 'read' parameter '{}'; mark it 'mut'", name),
                        span,
                    });
                }
                if let Some((_, kind)) = self
                    .loop_borrowed_collections
                    .iter()
                    .find(|(m, _)| m == name)
                {
                    return Err(TypeError {
                        message: format!("cannot modify {} '{}' while looping over it", kind, name),
                        span,
                    });
                }
                Ok((info.ty, Some(name.clone()), false))
            }
            AssignTarget::Field { object, field } => {
                self.ensure_mutable_lvalue(object, span)?;
                let obj_ty = self.check_expr(object, None)?;
                if let Type::Struct { module_idx, name } = obj_ty {
                    let sinfo = self.mono.all_structs.get(&(module_idx, name.clone())).unwrap();
                    let fty = sinfo
                        .fields
                        .iter()
                        .find(|(n, _)| n == field)
                        .map(|(_, t)| t.clone())
                        .ok_or_else(|| TypeError {
                            message: format!("struct '{}' has no field '{}'", name, field),
                            span,
                        })?;
                    let root = Self::root_ident(object);
                    Ok((fty, root, false))
                } else {
                    Err(TypeError {
                        message: format!(
                            "cannot access field '{}' on '{}'",
                            field,
                            obj_ty.display_name()
                        ),
                        span,
                    })
                }
            }
            AssignTarget::Index { object, index } => {
                let obj_ty = self.check_expr(object, None)?;
                let root = Self::root_ident(object);
                match obj_ty {
                    Type::List(inner) | Type::Array(inner, _) => {
                        self.ensure_mutable_lvalue(object, span)?;
                        let idx_ty = self.check_expr(index, Some(&Type::Int))?;
                        if !idx_ty.is_integer() {
                            return Err(TypeError {
                                message: format!(
                                    "index must be an integer, found '{}'",
                                    idx_ty.display_name()
                                ),
                                span,
                            });
                        }
                        Ok((*inner, root, false))
                    }
                    Type::Bytes => {
                        self.ensure_mutable_lvalue(object, span)?;
                        let idx_ty = self.check_expr(index, Some(&Type::Int))?;
                        if !idx_ty.is_integer() {
                            return Err(TypeError {
                                message: format!(
                                    "index must be an integer, found '{}'",
                                    idx_ty.display_name()
                                ),
                                span,
                            });
                        }
                        Ok((Type::U8, root, true))
                    }
                    Type::Map(k_ty, v_ty) => {
                        self.ensure_mutable_lvalue(object, span)?;
                        self.check_map_key_expr(index, &k_ty, "map key type mismatch")?;
                        Ok((*v_ty, root, false))
                    }
                    Type::Ptr(inner) => {
                        if self.unsafe_depth == 0 {
                            return Err(TypeError {
                                message: "writing through raw 'ptr[...]' requires an 'unsafe ... end' block".into(),
                                span,
                            });
                        }
                        let idx_ty = self.check_expr(index, Some(&Type::Int))?;
                        if !idx_ty.is_integer() {
                            return Err(TypeError {
                                message: format!(
                                    "pointer index must be an integer, found '{}'",
                                    idx_ty.display_name()
                                ),
                                span,
                            });
                        }
                        Ok((*inner, root, false))
                    }
                    other => Err(TypeError {
                        message: format!("cannot index-assign into '{}'", other.display_name()),
                        span,
                    }),
                }
            }
        }
    }

    fn root_ident(expr: &Expr) -> Option<String> {
        match &expr.kind {
            ExprKind::Ident(n) => Some(n.clone()),
            ExprKind::FieldAccess { object, .. } | ExprKind::Index { object, .. } => {
                Self::root_ident(object)
            }
            _ => None,
        }
    }

    fn ensure_mutable_lvalue(&self, expr: &Expr, span: Span) -> Result<(), TypeError> {
        match &expr.kind {
            ExprKind::Ident(name) => {
                let (scope_idx, info) = self.lookup_var_with_depth(name).ok_or_else(|| TypeError {
                    message: format!("unknown variable '{}'", name),
                    span,
                })?;
                if self
                    .active_lambdas
                    .last()
                    .is_some_and(|l| scope_idx < l.outer_scope_top)
                {
                    return Err(TypeError {
                        message: format!(
                            "cannot modify captured variable '{}' inside a closure",
                            name
                        ),
                        span,
                    });
                }
                if info.moved {
                    return Err(TypeError {
                        message: format!("use of moved variable '{}'", name),
                        span,
                    });
                }
                if info.param_mode == Some(ParamMode::Read) {
                    return Err(TypeError {
                        message: format!("cannot mutate 'read' parameter '{}'; mark it 'mut'", name),
                        span,
                    });
                }
                if let Some((_, kind)) = self
                    .loop_borrowed_collections
                    .iter()
                    .find(|(m, _)| m == name)
                {
                    return Err(TypeError {
                        message: format!("cannot modify {} '{}' while looping over it", kind, name),
                        span,
                    });
                }
                self.ensure_arena_bytes_valid(name, info, span)?;
                Ok(())
            }
            ExprKind::FieldAccess { object, .. } | ExprKind::Index { object, .. } => {
                self.ensure_mutable_lvalue(object, span)
            }
            _ => Err(TypeError {
                message: "expression is not a mutable variable".into(),
                span,
            }),
        }
    }

    fn expr_arena_source(&self, expr: &Expr) -> Option<(String, usize)> {
        match &expr.kind {
            ExprKind::MethodCall { object, method, .. } if method == "bytes" => {
                if let ExprKind::Ident(name) = &object.kind {
                    if let Some(info) = self.lookup_var(name) {
                        if info.ty == Type::Arena {
                            return Some((name.clone(), info.arena_gen));
                        }
                    }
                }
                None
            }
            ExprKind::Ident(name) => self.lookup_var(name).and_then(|v| v.arena_source.clone()),
            _ => None,
        }
    }

    fn ensure_arena_bytes_valid(
        &self,
        var_name: &str,
        info: &VarInfo,
        span: Span,
    ) -> Result<(), TypeError> {
        if let Some((arena_name, created_gen)) = &info.arena_source {
            let current_gen = self.lookup_var(arena_name).map(|a| a.arena_gen);
            if current_gen != Some(*created_gen) {
                return Err(TypeError {
                    message: format!(
                        "cannot use arena bytes '{}' after '{}.reset()'",
                        var_name, arena_name
                    ),
                    span,
                });
            }
        }
        Ok(())
    }

    fn expr_arena_origin(&self, expr: &Expr) -> Option<usize> {
        match &expr.kind {
            ExprKind::MethodCall { object, method, .. } if method == "bytes" => {
                if let ExprKind::Ident(name) = &object.kind {
                    if let Some(info) = self.lookup_var(name) {
                        if info.ty == Type::Arena {
                            return info.arena_depth;
                        }
                    }
                }
                None
            }
            ExprKind::Ident(name) => self.lookup_var(name).and_then(|v| v.arena_depth),
            _ => None,
        }
    }

    fn consume_if_owned_ident(&mut self, expr: &Expr, ty: &Type) -> Result<(), TypeError> {
        if !ty.is_owned(&self.mono.all_structs, &self.mono.all_enums) {
            return Ok(());
        }
        match &expr.kind {
            ExprKind::Ident(name) => {
                if let Some((_, kind)) = self
                    .loop_borrowed_collections
                    .iter()
                    .find(|(m, _)| m == name)
                {
                    return Err(TypeError {
                        message: format!("cannot move {} '{}' while looping over it", kind, name),
                        span: expr.span,
                    });
                }
                if let Some((scope_idx, _)) = self.lookup_var_with_depth(name) {
                    if self
                        .active_lambdas
                        .last()
                        .is_some_and(|l| scope_idx < l.outer_scope_top)
                    {
                        return Err(TypeError {
                            message: format!(
                                "cannot move captured variable '{}' inside a closure",
                                name
                            ),
                            span: expr.span,
                        });
                    }
                }
                if let Some(info) = self.lookup_var_mut(name) {
                    if info.param_mode == Some(ParamMode::Read) {
                        return Err(TypeError {
                            message: format!(
                                "cannot move out of 'read' parameter '{}'; mark it 'take'",
                                name
                            ),
                            span: expr.span,
                        });
                    }
                    if info.param_mode == Some(ParamMode::Mut) {
                        return Err(TypeError {
                            message: format!(
                                "cannot move out of 'mut' borrow '{}'; mark it 'take'",
                                name
                            ),
                            span: expr.span,
                        });
                    }
                    info.moved = true;
                }
            }
            ExprKind::FieldAccess { .. } => {
                if self.enum_variants.contains_key(&(expr.span.line, expr.span.col)) {
                    return Ok(());
                }
                return Err(TypeError {
                    message: format!(
                        "cannot move owned '{}' out of a field or list element; pass it as 'read' instead",
                        ty.display_name()
                    ),
                    span: expr.span,
                });
            }
            ExprKind::Index { .. } => {
                return Err(TypeError {
                    message: format!(
                        "cannot move owned '{}' out of a field or list element; pass it as 'read' instead",
                        ty.display_name()
                    ),
                    span: expr.span,
                });
            }
            _ => {}
        }
        Ok(())
    }

    fn types_compatible(&self, expected: &Type, got: &Type, expr: &Expr) -> bool {
        if expected == got {
            return true;
        }
        if matches!(expr.kind, ExprKind::Int(_)) && expected.is_integer() && *got == Type::Int {
            return true;
        }
        if matches!(expr.kind, ExprKind::Float(_)) && expected.is_float() && *got == Type::F64 {
            return true;
        }
        false
    }

    fn check_expr(&mut self, expr: &Expr, expected: Option<&Type>) -> Result<Type, TypeError> {
        let ty = self.check_expr_inner(expr, expected)?;
        self.expr_types.insert((expr.span.line, expr.span.col), ty.clone());
        Ok(ty)
    }

    fn check_call_args(
        &mut self,
        callee: &str,
        sig: &FnSig,
        args: &[Expr],
        call_span: Span,
    ) -> Result<Type, TypeError> {
        if sig.is_extern && self.unsafe_depth == 0 {
            return Err(TypeError {
                message: format!(
                    "calling extern function '{}' requires an 'unsafe ... end' block",
                    callee
                ),
                span: call_span,
            });
        }

        if args.len() != sig.params.len() {
            return Err(TypeError {
                message: format!(
                    "function '{}' expects {} argument(s), got {}",
                    callee,
                    sig.params.len(),
                    args.len()
                ),
                span: call_span,
            });
        }

        for (arg, (pname, mode, pty)) in args.iter().zip(sig.params.iter()) {
            if let Type::Trait {
                module_idx: tmod,
                name: tname,
            } = pty
            {
                let arg_ty = self.check_expr(arg, None)?;
                match &arg_ty {
                    Type::Trait {
                        module_idx: amod,
                        name: aname,
                    } if amod == tmod && aname == tname => {}
                    Type::Struct {
                        module_idx: smod,
                        name: sname,
                    } => {
                        let sinfo = self.mono.all_structs.get(&(*smod, sname.clone())).unwrap();
                        if !sinfo.traits.contains(&(*tmod, tname.clone())) {
                            return Err(TypeError {
                                message: format!(
                                    "argument '{}' to '{}': struct '{}' does not implement trait '{}'",
                                    pname, callee, sname, tname
                                ),
                                span: arg.span,
                            });
                        }
                    }
                    _ => {
                        return Err(TypeError {
                            message: format!(
                                "argument '{}' to '{}': expected trait '{}', found '{}'",
                                pname,
                                callee,
                                tname,
                                arg_ty.display_name()
                            ),
                            span: arg.span,
                        });
                    }
                }
                match mode {
                    ParamMode::Read => {}
                    ParamMode::Mut => self.ensure_mutable_lvalue(arg, arg.span)?,
                    ParamMode::Take => self.consume_if_owned_ident(arg, &arg_ty)?,
                }
                continue;
            }
            let arg_ty = self.check_expr(arg, Some(pty))?;
            if !self.types_compatible(pty, &arg_ty, arg) {
                return Err(TypeError {
                    message: format!(
                        "argument '{}' to '{}': expected '{}', found '{}'",
                        pname,
                        callee,
                        pty.display_name(),
                        arg_ty.display_name()
                    ),
                    span: arg.span,
                });
            }
            match mode {
                ParamMode::Read => {}
                ParamMode::Mut => {
                    self.ensure_mutable_lvalue(arg, arg.span)?;
                }
                ParamMode::Take => {
                    self.consume_if_owned_ident(arg, pty)?;
                }
            }
        }
        if sig.is_async {
            for (arg, (pname, mode, pty)) in args.iter().zip(sig.params.iter()) {
                self.check_async_arg_safety("calling async fn", callee, *mode, pname, pty, arg)?;
            }
            return Ok(Type::Future(Box::new(sig.return_type.clone())));
        }
        Ok(sig.return_type.clone())
    }

    fn check_async_arg_safety(
        &mut self,
        verb: &str,
        callee: &str,
        mode: ParamMode,
        pname: &str,
        pty: &Type,
        arg: &Expr,
    ) -> Result<(), TypeError> {
        if mode == ParamMode::Mut {
            return Err(TypeError {
                message: format!(
                    "cannot {} '{}': parameter '{}' is 'mut' (shared mutable borrows across threads are disallowed)",
                    verb, callee, pname
                ),
                span: arg.span,
            });
        }
        if matches!(pty, Type::Ptr(_)) {
            return Err(TypeError {
                message: format!(
                    "cannot send raw 'ptr[...]' argument '{}' across threads in {}",
                    pname, verb
                ),
                span: arg.span,
            });
        }
        if mode == ParamMode::Read
            && pty.has_mutable_heap_ref(&self.mono.all_structs, &self.mono.all_enums)
        {
            return Err(TypeError {
                message: format!(
                    "cannot share '{}' by 'read' across threads in {}; mark parameter '{}' as 'take'",
                    pty.display_name(),
                    verb,
                    pname
                ),
                span: arg.span,
            });
        }
        if mode == ParamMode::Take {
            self.consume_if_owned_ident(arg, pty)?;
        } else if verb == "spawn" && !pty.is_thread_shared() {
            self.consume_if_owned_ident(arg, pty)?;
        }
        Ok(())
    }

    fn check_struct_fields(
        &mut self,
        mod_idx: usize,
        name: &str,
        type_args: &[TypeExpr],
        fields: &[(String, Expr)],
        expected: Option<&Type>,
        span: Span,
    ) -> Result<Type, TypeError> {
        if self.mono.generic_structs.contains_key(&(mod_idx, name.to_string())) {
            return self.check_generic_struct_lit(mod_idx, name, type_args, fields, expected, span);
        }
        if !type_args.is_empty() {
            return Err(TypeError {
                message: format!("struct '{}' is not generic", name),
                span,
            });
        }
        let sinfo = self
            .mono
            .all_structs
            .get(&(mod_idx, name.to_string()))
            .ok_or_else(|| TypeError {
                message: format!("unknown struct '{}'", name),
                span,
            })?
            .clone();
        if fields.len() != sinfo.fields.len() {
            return Err(TypeError {
                message: format!(
                    "struct '{}' expects {} field(s), got {}",
                    name,
                    sinfo.fields.len(),
                    fields.len()
                ),
                span,
            });
        }
        for (fname, fexpr) in fields {
            let expected_ty = sinfo
                .fields
                .iter()
                .find(|(n, _)| n == fname)
                .map(|(_, t)| t.clone())
                .ok_or_else(|| TypeError {
                    message: format!("struct '{}' has no field '{}'", name, fname),
                    span: fexpr.span,
                })?;
            let got_ty = self.check_expr(fexpr, Some(&expected_ty))?;
            if !self.types_compatible(&expected_ty, &got_ty, fexpr) {
                return Err(TypeError {
                    message: format!(
                        "field '{}' of '{}': expected '{}', found '{}'",
                        fname,
                        name,
                        expected_ty.display_name(),
                        got_ty.display_name()
                    ),
                    span: fexpr.span,
                });
            }
            self.consume_if_owned_ident(fexpr, &expected_ty)?;
        }
        Ok(Type::Struct {
            module_idx: mod_idx,
            name: name.to_string(),
        })
    }

    fn check_generic_struct_lit(
        &mut self,
        mod_idx: usize,
        base_name: &str,
        type_args: &[TypeExpr],
        fields: &[(String, Expr)],
        expected: Option<&Type>,
        span: Span,
    ) -> Result<Type, TypeError> {
        let template = self
            .mono
            .generic_structs
            .get(&(mod_idx, base_name.to_string()))
            .unwrap()
            .clone();
        if fields.len() != template.fields.len() {
            return Err(TypeError {
                message: format!(
                    "struct '{}' expects {} field(s), got {}",
                    base_name,
                    template.fields.len(),
                    fields.len()
                ),
                span,
            });
        }

        if !type_args.is_empty() {
            let mut resolved_args = Vec::with_capacity(type_args.len());
            for ta in type_args {
                resolved_args.push(self.resolve_type(ta, span)?);
            }
            let inst_name = self.mono.instantiate_struct(mod_idx, base_name, resolved_args, span)?;
            self.struct_lit_targets
                .insert((span.line, span.col), (mod_idx, inst_name.clone()));
            return self.check_struct_fields(mod_idx, &inst_name, &[], fields, expected, span);
        }

        let tp_set: HashSet<String> = template.type_params.iter().cloned().collect();
        let mut bindings: HashMap<String, Type> = HashMap::new();
        if let Some(Type::Struct {
            module_idx: emod,
            name: ename,
        }) = expected
        {
            if let Some((omod, obase, oargs)) =
                self.mono.struct_origins.get(&(*emod, ename.clone()))
            {
                if *omod == mod_idx && obase == base_name {
                    for (tp, ty) in template.type_params.iter().zip(oargs.iter()) {
                        bindings.insert(tp.clone(), ty.clone());
                    }
                }
            }
        }

        let mut checked_vals: Vec<(String, Type, &Expr)> = Vec::with_capacity(fields.len());
        let mod_imports = self.mono.module_imports[mod_idx].clone();
        for (fname, fexpr) in fields {
            let fdecl = template
                .fields
                .iter()
                .find(|f| &f.name == fname)
                .ok_or_else(|| TypeError {
                    message: format!("struct '{}' has no field '{}'", base_name, fname),
                    span: fexpr.span,
                })?;
            let gt = self.check_expr(fexpr, None)?;
            unify_type_expr(
                &fdecl.ty,
                &gt,
                mod_idx,
                &mod_imports,
                &tp_set,
                &mut bindings,
                &self.mono.struct_origins,
                &self.mono.enum_origins,
            );
            checked_vals.push((fname.clone(), gt, fexpr));
        }

        let mut resolved_args = Vec::with_capacity(template.type_params.len());
        for tp in &template.type_params {
            let ty = bindings.get(tp).cloned().ok_or_else(|| TypeError {
                message: format!(
                    "cannot infer type argument '{}' for struct '{}'; write {}[...]",
                    tp, base_name, base_name
                ),
                span,
            })?;
            resolved_args.push(ty);
        }

        let inst_name = self.mono.instantiate_struct(mod_idx, base_name, resolved_args, span)?;
        self.struct_lit_targets
            .insert((span.line, span.col), (mod_idx, inst_name.clone()));
        let sinfo = self
            .mono
            .all_structs
            .get(&(mod_idx, inst_name.clone()))
            .unwrap()
            .clone();
        for (fname, got_ty, fexpr) in checked_vals {
            let expected_ty = sinfo
                .fields
                .iter()
                .find(|(n, _)| n == &fname)
                .map(|(_, t)| t.clone())
                .unwrap();
            if !self.types_compatible(&expected_ty, &got_ty, fexpr) {
                return Err(TypeError {
                    message: format!(
                        "field '{}' of '{}': expected '{}', found '{}'",
                        fname,
                        inst_name,
                        expected_ty.display_name(),
                        got_ty.display_name()
                    ),
                    span: fexpr.span,
                });
            }
            self.consume_if_owned_ident(fexpr, &expected_ty)?;
        }
        Ok(Type::Struct {
            module_idx: mod_idx,
            name: inst_name,
        })
    }

    fn check_expr_inner(&mut self, expr: &Expr, expected: Option<&Type>) -> Result<Type, TypeError> {
        match &expr.kind {
            ExprKind::Int(_) => {
                if let Some(exp) = expected {
                    if exp.is_integer() {
                        return Ok(exp.clone());
                    }
                }
                Ok(Type::Int)
            }
            ExprKind::Float(_) => {
                if let Some(exp) = expected {
                    if exp.is_float() {
                        return Ok(exp.clone());
                    }
                }
                Ok(Type::F64)
            }
            ExprKind::Str(_) => Ok(Type::Str),
            ExprKind::Bool(_) => Ok(Type::Bool),
            ExprKind::Ident(name) => {
                if let Some((scope_idx, info)) = self.lookup_var_with_depth(name) {
                    let info = info.clone();
                    if info.moved {
                        return Err(TypeError {
                            message: format!("use of moved variable '{}'", name),
                            span: expr.span,
                        });
                    }
                    self.ensure_arena_bytes_valid(name, &info, expr.span)?;
                    self.record_lambda_capture(name, scope_idx, &info, expr.span)?;
                    return Ok(info.ty);
                }
                if let Some(sig) = self
                    .mono
                    .all_functions
                    .get(&(self.module_idx, name.clone()))
                    .cloned()
                {
                    if !sig.is_extern
                        && !sig.is_async
                        && sig.params.iter().all(|(_, m, _)| *m == ParamMode::Read)
                    {
                        self.fn_value_refs
                            .insert((expr.span.line, expr.span.col), (self.module_idx, name.clone()));
                        return Ok(Type::Fn {
                            params: sig.params.into_iter().map(|(_, _, t)| t).collect(),
                            ret: Box::new(sig.return_type),
                        });
                    }
                }
                Err(TypeError {
                    message: format!("unknown variable '{}'", name),
                    span: expr.span,
                })
            }
            ExprKind::List(items) => {
                if let Some(Type::Array(inner, len)) = expected {
                    if items.is_empty() {
                        return Ok(Type::Array(inner.clone(), *len));
                    }
                    if items.len() != *len {
                        return Err(TypeError {
                            message: format!(
                                "expected {} element(s) for 'array[{}, {}]', got {}",
                                len,
                                inner.display_name(),
                                len,
                                items.len()
                            ),
                            span: expr.span,
                        });
                    }
                    for item in items {
                        let it_ty = self.check_expr(item, Some(inner))?;
                        if !self.types_compatible(inner, &it_ty, item) {
                            return Err(TypeError {
                                message: format!(
                                    "array element type mismatch: expected '{}', found '{}'",
                                    inner.display_name(),
                                    it_ty.display_name()
                                ),
                                span: item.span,
                            });
                        }
                    }
                    for item in items {
                        self.consume_if_owned_ident(item, inner)?;
                    }
                    return Ok(Type::Array(inner.clone(), *len));
                }
                if items.is_empty() {
                    if let Some(Type::List(inner)) = expected {
                        return Ok(Type::List(inner.clone()));
                    }
                    return Err(TypeError {
                        message: "cannot infer type of empty list; write e.g. 'let list[int] xs = []'".into(),
                        span: expr.span,
                    });
                }
                let expected_elem = match expected {
                    Some(Type::List(inner)) => Some(inner.as_ref()),
                    _ => None,
                };
                let first_ty = self.check_expr(&items[0], expected_elem)?;
                for item in &items[1..] {
                    let it_ty = self.check_expr(item, Some(&first_ty))?;
                    if it_ty != first_ty {
                        return Err(TypeError {
                            message: format!(
                                "list elements must have the same type: expected '{}', found '{}'",
                                first_ty.display_name(),
                                it_ty.display_name()
                            ),
                            span: item.span,
                        });
                    }
                }
                for item in items {
                    self.consume_if_owned_ident(item, &first_ty)?;
                }
                Ok(Type::List(Box::new(first_ty)))
            }
            ExprKind::Map(entries) => {
                let (exp_k, exp_v) = match expected {
                    Some(Type::Map(k, v)) => (Some(k.as_ref()), Some(v.as_ref())),
                    _ => (None, None),
                };
                if entries.is_empty() {
                    if let Some(Type::Map(k, v)) = expected {
                        validate_map_types(k, v, expr.span)?;
                        return Ok(Type::Map(k.clone(), v.clone()));
                    }
                    return Err(TypeError {
                        message: "cannot infer type of empty map; write e.g. 'let map[str, int] m = {}'".into(),
                        span: expr.span,
                    });
                }
                let first_k = self.check_expr(&entries[0].0, exp_k)?;
                let final_k = if let Some(ek) = exp_k {
                    if !self.types_compatible(ek, &first_k, &entries[0].0) {
                        return Err(TypeError {
                            message: format!(
                                "map key type mismatch: expected '{}', found '{}'",
                                ek.display_name(),
                                first_k.display_name()
                            ),
                            span: entries[0].0.span,
                        });
                    }
                    ek.clone()
                } else {
                    first_k
                };
                let first_v = self.check_expr(&entries[0].1, exp_v)?;
                let final_v = if let Some(ev) = exp_v {
                    if !self.types_compatible(ev, &first_v, &entries[0].1) {
                        return Err(TypeError {
                            message: format!(
                                "map value type mismatch: expected '{}', found '{}'",
                                ev.display_name(),
                                first_v.display_name()
                            ),
                            span: entries[0].1.span,
                        });
                    }
                    ev.clone()
                } else {
                    first_v
                };
                validate_map_types(&final_k, &final_v, expr.span)?;

                for (kexpr, vexpr) in &entries[1..] {
                    let kt = self.check_expr(kexpr, Some(&final_k))?;
                    if !self.types_compatible(&final_k, &kt, kexpr) {
                        return Err(TypeError {
                            message: format!(
                                "map keys must have the same type: expected '{}', found '{}'",
                                final_k.display_name(),
                                kt.display_name()
                            ),
                            span: kexpr.span,
                        });
                    }
                    let vt = self.check_expr(vexpr, Some(&final_v))?;
                    if !self.types_compatible(&final_v, &vt, vexpr) {
                        return Err(TypeError {
                            message: format!(
                                "map values must have the same type: expected '{}', found '{}'",
                                final_v.display_name(),
                                vt.display_name()
                            ),
                            span: vexpr.span,
                        });
                    }
                }
                for (_, vexpr) in entries {
                    self.consume_if_owned_ident(vexpr, &final_v)?;
                }
                Ok(Type::Map(Box::new(final_k), Box::new(final_v)))
            }
            ExprKind::Range { start, end } => {
                let st = self.check_expr(start, Some(&Type::Int))?;
                let en = self.check_expr(end, Some(&Type::Int))?;
                if st != Type::Int || en != Type::Int {
                    return Err(TypeError {
                        message: "range bounds '..' must be 'int'".into(),
                        span: expr.span,
                    });
                }
                Ok(Type::Range)
            }
            ExprKind::Unary { op, expr: inner } => {
                let it = self.check_expr(inner, expected)?;
                match op {
                    UnOp::Neg => {
                        if !it.is_numeric() {
                            return Err(TypeError {
                                message: format!("cannot negate '{}'", it.display_name()),
                                span: expr.span,
                            });
                        }
                        Ok(it)
                    }
                    UnOp::Not => {
                        if it != Type::Bool {
                            return Err(TypeError {
                                message: format!("'not' requires bool, found '{}'", it.display_name()),
                                span: expr.span,
                            });
                        }
                        Ok(Type::Bool)
                    }
                    UnOp::BitNot => {
                        if !it.is_integer() {
                            return Err(TypeError {
                                message: format!(
                                    "'~' requires an integer type, found '{}'",
                                    it.display_name()
                                ),
                                span: expr.span,
                            });
                        }
                        Ok(it)
                    }
                }
            }
            ExprKind::Binary { op, left, right } => self.check_binary(*op, left, right, expected, expr.span),
            ExprKind::Call {
                callee,
                type_args,
                args,
            } => self.check_call(callee, type_args, args, expected, expr.span),
            ExprKind::CallExpr { callee, args } => self.check_call_expr(callee, args, expr.span),
            ExprKind::Lambda {
                params,
                body,
                is_expr_body,
                span,
            } => self.check_lambda(params, body, *is_expr_body, expected, *span),
            ExprKind::MethodCall {
                object,
                method,
                type_args,
                args,
            } => self.check_method_call(object, method, type_args, args, expected, expr.span),
            ExprKind::StructLit {
                name,
                type_args,
                fields,
            } => self.check_struct_fields(self.module_idx, name, type_args, fields, expected, expr.span),
            ExprKind::ModuleStructLit {
                module,
                name,
                type_args,
                fields,
            } => {
                let &target_idx = self.imports.get(module).ok_or_else(|| TypeError {
                    message: format!("unknown module '{}'", module),
                    span: expr.span,
                })?;
                self.check_struct_fields(target_idx, name, type_args, fields, expected, expr.span)
            }
            ExprKind::GenericRef { name, .. } => Err(TypeError {
                message: format!(
                    "generic type '{}' cannot be used as a value without '.Variant' or '(...)'",
                    name
                ),
                span: expr.span,
            }),
            ExprKind::FieldAccess {
                object,
                field,
                type_args,
            } => {
                if !type_args.is_empty() {
                    return Err(TypeError {
                        message: format!(
                            "generic qualifier '{}.{}[...]' requires '.Variant' or '(...)'",
                            "", field
                        ),
                        span: expr.span,
                    });
                }
                match self.try_resolve_enum_qualifier(object) {
                    Some(EnumQualifier::Concrete(emod, ename)) => {
                        return self.check_enum_unit_variant(emod, &ename, field, expr.span);
                    }
                    Some(EnumQualifier::Generic {
                        mod_idx,
                        base_name,
                        type_args: qargs,
                    }) => {
                        return self.check_generic_enum_unit(
                            mod_idx,
                            &base_name,
                            &qargs,
                            field,
                            expected,
                            expr.span,
                        );
                    }
                    None => {}
                }
                let obj_ty = self.check_expr(object, None)?;
                match obj_ty {
                    Type::Struct { module_idx, name } => {
                        let sinfo = self.mono.all_structs.get(&(module_idx, name.clone())).unwrap();
                        sinfo
                            .fields
                            .iter()
                            .find(|(n, _)| n == field)
                            .map(|(_, t)| t.clone())
                            .ok_or_else(|| TypeError {
                                message: format!("struct '{}' has no field '{}'", name, field),
                                span: expr.span,
                            })
                    }
                    other => Err(TypeError {
                        message: format!(
                            "cannot access field '{}' on '{}'",
                            field,
                            other.display_name()
                        ),
                        span: expr.span,
                    }),
                }
            }
            ExprKind::Index { object, index } => {
                let obj_ty = self.check_expr(object, None)?;
                match obj_ty {
                    Type::List(inner) | Type::Array(inner, _) => {
                        let idx_ty = self.check_expr(index, Some(&Type::Int))?;
                        if !idx_ty.is_integer() {
                            return Err(TypeError {
                                message: format!(
                                    "index must be an integer, found '{}'",
                                    idx_ty.display_name()
                                ),
                                span: index.span,
                            });
                        }
                        Ok(*inner)
                    }
                    Type::Bytes | Type::Str => {
                        let idx_ty = self.check_expr(index, Some(&Type::Int))?;
                        if !idx_ty.is_integer() {
                            return Err(TypeError {
                                message: format!(
                                    "index must be an integer, found '{}'",
                                    idx_ty.display_name()
                                ),
                                span: index.span,
                            });
                        }
                        Ok(Type::U8)
                    }
                    Type::Map(k_ty, v_ty) => {
                        self.check_map_key_expr(index, &k_ty, "map key type mismatch")?;
                        Ok(*v_ty)
                    }
                    Type::Ptr(inner) => {
                        if self.unsafe_depth == 0 {
                            return Err(TypeError {
                                message: "reading through raw 'ptr[...]' requires an 'unsafe ... end' block".into(),
                                span: expr.span,
                            });
                        }
                        let idx_ty = self.check_expr(index, Some(&Type::Int))?;
                        if !idx_ty.is_integer() {
                            return Err(TypeError {
                                message: format!(
                                    "pointer index must be an integer, found '{}'",
                                    idx_ty.display_name()
                                ),
                                span: index.span,
                            });
                        }
                        Ok(*inner)
                    }
                    other => Err(TypeError {
                        message: format!("cannot index into '{}'", other.display_name()),
                        span: expr.span,
                    }),
                }
            }
            ExprKind::Cast { expr: inner, ty } => {
                let from_ty = self.check_expr(inner, None)?;
                let to_ty = self.resolve_type(ty, expr.span)?;
                ensure_no_trait(&to_ty, expr.span)?;
                let is_ptr_cast = matches!(from_ty, Type::Ptr(_)) || matches!(to_ty, Type::Ptr(_));
                if is_ptr_cast {
                    let valid_ptr_cast = match (&from_ty, &to_ty) {
                        (Type::Ptr(_), Type::Ptr(_)) => true,
                        (t, Type::Ptr(_)) if t.is_integer() => true,
                        (Type::Ptr(_), t) if t.is_integer() => true,
                        _ => false,
                    };
                    if !valid_ptr_cast {
                        return Err(TypeError {
                            message: format!(
                                "cannot cast '{}' to '{}'",
                                from_ty.display_name(),
                                to_ty.display_name()
                            ),
                            span: expr.span,
                        });
                    }
                    if self.unsafe_depth == 0 {
                        return Err(TypeError {
                            message: "casting to or from raw 'ptr[...]' requires an 'unsafe ... end' block".into(),
                            span: expr.span,
                        });
                    }
                    return Ok(to_ty);
                }
                if !from_ty.is_numeric() || !to_ty.is_numeric() {
                    return Err(TypeError {
                        message: format!(
                            "cannot cast '{}' to '{}'",
                            from_ty.display_name(),
                            to_ty.display_name()
                        ),
                        span: expr.span,
                    });
                }
                Ok(to_ty)
            }
            ExprKind::Ok(inner) => {
                let exp_inner = match expected {
                    Some(Type::Result(t)) => Some(t.as_ref()),
                    _ => None,
                };
                let got = self.check_expr(inner, exp_inner)?;
                self.consume_if_owned_ident(inner, &got)?;
                Ok(Type::Result(Box::new(got)))
            }
            ExprKind::Err(inner) => {
                let msg_ty = self.check_expr(inner, Some(&Type::Str))?;
                if msg_ty != Type::Str {
                    return Err(TypeError {
                        message: format!(
                            "err(...) expects str message, found '{}'",
                            msg_ty.display_name()
                        ),
                        span: inner.span,
                    });
                }
                self.consume_if_owned_ident(inner, &Type::Str)?;
                match expected {
                    Some(Type::Result(t)) => Ok(Type::Result(t.clone())),
                    _ => Err(TypeError {
                        message: "cannot infer Result type for 'err(...)'; annotate variable or function return type".into(),
                        span: expr.span,
                    }),
                }
            }
            ExprKind::Try(inner) => self.check_try(inner, expected, expr.span),
            ExprKind::Await(inner) => self.check_await(inner, expected, expr.span),
            ExprKind::Spawn {
                module,
                callee,
                type_args,
                args,
            } => {
                let target_idx = if let Some(alias) = module {
                    *self.imports.get(alias).ok_or_else(|| TypeError {
                        message: format!("unknown module '{}'", alias),
                        span: expr.span,
                    })?
                } else {
                    self.module_idx
                };
                if self.mono.generic_fns.contains_key(&(target_idx, callee.clone())) {
                    let (inst_name, sig, prechecked_args) = self.resolve_generic_fn_inst(
                        target_idx,
                        callee,
                        callee,
                        type_args,
                        args,
                        None,
                        expr.span,
                    )?;
                    if sig.is_async {
                        return Err(TypeError {
                            message: format!(
                                "cannot use 'spawn' with async fn '{}'; call '{}()' directly",
                                callee, callee
                            ),
                            span: expr.span,
                        });
                    }
                    if sig.params.iter().any(|(_, _, t)| matches!(t, Type::Trait { .. })) {
                        return Err(TypeError {
                            message: "spawning trait-generic functions is not supported yet".into(),
                            span: expr.span,
                        });
                    }
                    for ((arg, arg_ty), (pname, mode, pty)) in
                        prechecked_args.iter().zip(sig.params.iter())
                    {
                        if !self.types_compatible(pty, arg_ty, arg) {
                            return Err(TypeError {
                                message: format!(
                                    "argument '{}' to 'spawn {}': expected '{}', found '{}'",
                                    pname,
                                    callee,
                                    pty.display_name(),
                                    arg_ty.display_name()
                                ),
                                span: arg.span,
                            });
                        }
                        self.check_async_arg_safety("spawn", callee, *mode, pname, pty, arg)?;
                    }
                    self.spawn_targets
                        .insert((expr.span.line, expr.span.col), (target_idx, inst_name));
                    return Ok(Type::Thread(Box::new(sig.return_type)));
                }
                if !type_args.is_empty() {
                    return Err(TypeError {
                        message: format!("function '{}' is not generic", callee),
                        span: expr.span,
                    });
                }
                let sig = self
                    .mono
                    .all_functions
                    .get(&(target_idx, callee.clone()))
                    .ok_or_else(|| TypeError {
                        message: format!("unknown function '{}' in spawn", callee),
                        span: expr.span,
                    })?
                    .clone();
                if sig.is_extern {
                    return Err(TypeError {
                        message: "cannot spawn an extern function directly; wrap it in an ELang 'fn'".into(),
                        span: expr.span,
                    });
                }
                if sig.is_async {
                    return Err(TypeError {
                        message: format!(
                            "cannot use 'spawn' with async fn '{}'; call '{}()' directly",
                            callee, callee
                        ),
                        span: expr.span,
                    });
                }
                if sig.params.iter().any(|(_, _, t)| matches!(t, Type::Trait { .. })) {
                    return Err(TypeError {
                        message: "spawning trait-generic functions is not supported yet".into(),
                        span: expr.span,
                    });
                }
                if args.len() != sig.params.len() {
                    return Err(TypeError {
                        message: format!(
                            "function '{}' expects {} argument(s), got {}",
                            callee,
                            sig.params.len(),
                            args.len()
                        ),
                        span: expr.span,
                    });
                }
                for (arg, (pname, mode, pty)) in args.iter().zip(sig.params.iter()) {
                    if *mode == ParamMode::Mut {
                        return Err(TypeError {
                            message: format!(
                                "cannot spawn '{}': parameter '{}' is 'mut' (shared mutable borrows across threads are disallowed)",
                                callee, pname
                            ),
                            span: arg.span,
                        });
                    }
                    if matches!(pty, Type::Ptr(_)) {
                        return Err(TypeError {
                            message: format!(
                                "cannot send raw 'ptr[...]' argument '{}' across threads in spawn",
                                pname
                            ),
                            span: arg.span,
                        });
                    }
                    if *mode == ParamMode::Read
                        && pty.has_mutable_heap_ref(&self.mono.all_structs, &self.mono.all_enums)
                    {
                        return Err(TypeError {
                            message: format!(
                                "cannot share '{}' by 'read' across threads in spawn; mark parameter '{}' as 'take'",
                                pty.display_name(),
                                pname
                            ),
                            span: arg.span,
                        });
                    }
                    let arg_ty = self.check_expr(arg, Some(pty))?;
                    if !self.types_compatible(pty, &arg_ty, arg) {
                        return Err(TypeError {
                            message: format!(
                                "argument '{}' to 'spawn {}': expected '{}', found '{}'",
                                pname,
                                callee,
                                pty.display_name(),
                                arg_ty.display_name()
                            ),
                            span: arg.span,
                        });
                    }
                    if !(*mode == ParamMode::Read && pty.is_thread_shared()) {
                        self.consume_if_owned_ident(arg, pty)?;
                    }
                }
                self.spawn_targets
                    .insert((expr.span.line, expr.span.col), (target_idx, callee.clone()));
                Ok(Type::Thread(Box::new(sig.return_type)))
            }
        }
    }

    fn check_binary(
        &mut self,
        op: BinOp,
        left: &Expr,
        right: &Expr,
        expected: Option<&Type>,
        span: Span,
    ) -> Result<Type, TypeError> {
        if matches!(left.kind, ExprKind::Binary { .. }) {
            let mut chain: Vec<(BinOp, &Expr, Span)> = vec![(op, right, span)];
            let mut cur = left;
            while let ExprKind::Binary {
                op: bop,
                left: bl,
                right: br,
            } = &cur.kind
            {
                chain.push((*bop, br, cur.span));
                cur = bl;
            }
            let mut lt = self.check_expr(cur, None)?;
            let mut is_first = true;
            for (cop, r_expr, cspan) in chain.into_iter().rev() {
                let is_math = matches!(
                    cop,
                    BinOp::Add
                        | BinOp::Sub
                        | BinOp::Mul
                        | BinOp::Div
                        | BinOp::Mod
                        | BinOp::BitAnd
                        | BinOp::BitOr
                        | BinOp::BitXor
                        | BinOp::Shl
                        | BinOp::Shr
                );
                let init_exp = if is_math {
                    expected.filter(|t| t.is_numeric())
                } else {
                    None
                };
                if is_first
                    && ((matches!(cur.kind, ExprKind::Int(_))
                        && !matches!(r_expr.kind, ExprKind::Int(_)))
                        || (matches!(cur.kind, ExprKind::Float(_))
                            && !matches!(r_expr.kind, ExprKind::Float(_))))
                {
                    let rt = self.check_expr(r_expr, init_exp)?;
                    lt = self.check_expr(cur, Some(&rt))?;
                    lt = self.finish_binary_check(cop, Some(cur), &lt, r_expr, &rt, cspan)?;
                } else {
                    let rt = self.check_expr(r_expr, Some(&lt))?;
                    lt = self.finish_binary_check(cop, if is_first { Some(cur) } else { None }, &lt, r_expr, &rt, cspan)?;
                }
                is_first = false;
                self.expr_types.insert((cspan.line, cspan.col), lt.clone());
            }
            return Ok(lt);
        }
        let is_math = matches!(
            op,
            BinOp::Add
                | BinOp::Sub
                | BinOp::Mul
                | BinOp::Div
                | BinOp::Mod
                | BinOp::BitAnd
                | BinOp::BitOr
                | BinOp::BitXor
                | BinOp::Shl
                | BinOp::Shr
        );
        let init_exp = if is_math {
            expected.filter(|t| t.is_numeric())
        } else {
            None
        };
        let (lt, rt) = if (matches!(left.kind, ExprKind::Int(_))
            && !matches!(right.kind, ExprKind::Int(_)))
            || (matches!(left.kind, ExprKind::Float(_))
                && !matches!(right.kind, ExprKind::Float(_)))
        {
            let rt = self.check_expr(right, init_exp)?;
            let lt = self.check_expr(left, Some(&rt))?;
            (lt, rt)
        } else {
            let lt = self.check_expr(left, init_exp)?;
            let rt = self.check_expr(right, Some(&lt))?;
            (lt, rt)
        };
        self.finish_binary_check(op, Some(left), &lt, right, &rt, span)
    }

    fn finish_binary_check(
        &self,
        op: BinOp,
        left_opt: Option<&Expr>,
        lt: &Type,
        right: &Expr,
        rt: &Type,
        span: Span,
    ) -> Result<Type, TypeError> {
        let compat_lr = self.types_compatible(lt, rt, right);
        let compat_rl = left_opt
            .map(|l| self.types_compatible(rt, lt, l))
            .unwrap_or(false);
        match op {
            BinOp::Add if *lt == Type::Str && *rt == Type::Str => Ok(Type::Str),
            BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Mod => {
                if !lt.is_numeric() {
                    return Err(TypeError {
                        message: format!("cannot do arithmetic on '{}'", lt.display_name()),
                        span,
                    });
                }
                if op == BinOp::Mod && !lt.is_integer() {
                    return Err(TypeError {
                        message: "'%' requires integer types".into(),
                        span,
                    });
                }
                if !compat_lr && !compat_rl {
                    return Err(TypeError {
                        message: format!(
                            "type mismatch in math: '{}' vs '{}'",
                            lt.display_name(),
                            rt.display_name()
                        ),
                        span,
                    });
                }
                Ok(lt.clone())
            }
            BinOp::BitAnd | BinOp::BitOr | BinOp::BitXor | BinOp::Shl | BinOp::Shr => {
                if !lt.is_integer() {
                    return Err(TypeError {
                        message: format!(
                            "bitwise operator requires an integer type, found '{}'",
                            lt.display_name()
                        ),
                        span,
                    });
                }
                if !compat_lr && !compat_rl {
                    return Err(TypeError {
                        message: format!(
                            "type mismatch in bitwise operation: '{}' vs '{}'",
                            lt.display_name(),
                            rt.display_name()
                        ),
                        span,
                    });
                }
                Ok(lt.clone())
            }
            BinOp::Eq | BinOp::NotEq => {
                if !compat_lr && !compat_rl {
                    return Err(TypeError {
                        message: format!(
                            "cannot compare '{}' and '{}'",
                            lt.display_name(),
                            rt.display_name()
                        ),
                        span,
                    });
                }
                if !self.can_compare_eq(lt) {
                    return Err(TypeError {
                        message: format!("type '{}' does not support '==' / '!='", lt.display_name()),
                        span,
                    });
                }
                Ok(Type::Bool)
            }
            BinOp::Lt | BinOp::LtEq | BinOp::Gt | BinOp::GtEq => {
                if !lt.is_numeric() || !compat_lr {
                    return Err(TypeError {
                        message: format!(
                            "cannot order '{}' and '{}'",
                            lt.display_name(),
                            rt.display_name()
                        ),
                        span,
                    });
                }
                Ok(Type::Bool)
            }
            BinOp::And | BinOp::Or => {
                if *lt != Type::Bool || *rt != Type::Bool {
                    return Err(TypeError {
                        message: "'and'/'or' require bool operands".into(),
                        span,
                    });
                }
                Ok(Type::Bool)
            }
        }
    }

    fn check_call(
        &mut self,
        callee: &str,
        type_args: &[TypeExpr],
        args: &[Expr],
        expected: Option<&Type>,
        span: Span,
    ) -> Result<Type, TypeError> {
        if callee == "ask" {
            if args.len() > 1 {
                return Err(TypeError {
                    message: "ask() expects 0 or 1 argument (an optional str prompt)".into(),
                    span,
                });
            }
            if let Some(prompt) = args.first() {
                let pty = self.check_expr(prompt, Some(&Type::Str))?;
                if pty != Type::Str {
                    return Err(TypeError {
                        message: format!(
                            "ask() prompt must be 'str', found '{}'",
                            pty.display_name()
                        ),
                        span: prompt.span,
                    });
                }
            }
            return match expected {
                None | Some(Type::Str) => Ok(Type::Str),
                Some(t) if t.is_numeric() => Ok(t.clone()),
                Some(Type::Result(inner)) if **inner == Type::Str || inner.is_numeric() => {
                    Ok(Type::Result(inner.clone()))
                }
                Some(other) => Err(TypeError {
                    message: format!("'ask' cannot produce type '{}'", other.display_name()),
                    span,
                }),
            };
        }
        if callee == "Mutex" || callee == "RwLock" {
            let is_rw = callee == "RwLock";
            if args.len() != 1 {
                return Err(TypeError {
                    message: format!("{}[T](val) expects 1 initial value argument", callee),
                    span,
                });
            }
            let explicit_inner = if type_args.len() == 1 {
                Some(self.resolve_type(&type_args[0], span)?)
            } else if type_args.is_empty() {
                match expected {
                    Some(Type::Mutex(it)) if !is_rw => Some((**it).clone()),
                    Some(Type::RwLock(it)) if is_rw => Some((**it).clone()),
                    _ => None,
                }
            } else {
                return Err(TypeError {
                    message: format!("{} expects 1 type argument, got {}", callee, type_args.len()),
                    span,
                });
            };
            let val_ty = self.check_expr(&args[0], explicit_inner.as_ref())?;
            let inner = if let Some(ei) = explicit_inner {
                if !self.types_compatible(&ei, &val_ty, &args[0]) {
                    return Err(TypeError {
                        message: format!(
                            "{}[{}](...) expects '{}', found '{}'",
                            callee,
                            ei.display_name(),
                            ei.display_name(),
                            val_ty.display_name()
                        ),
                        span: args[0].span,
                    });
                }
                ei
            } else {
                val_ty
            };
            validate_chan_elem(&inner, span)?;
            self.consume_if_owned_ident(&args[0], &inner)?;
            return Ok(if is_rw {
                Type::RwLock(Box::new(inner))
            } else {
                Type::Mutex(Box::new(inner))
            });
        }
        if callee == "Chan" {
            if args.len() > 1 {
                return Err(TypeError {
                    message: "Chan[T]() expects 0 or 1 argument (optional int capacity)".into(),
                    span,
                });
            }
            let inner = if type_args.len() == 1 {
                self.resolve_type(&type_args[0], span)?
            } else if type_args.is_empty() {
                match expected {
                    Some(Type::Chan(it)) => (**it).clone(),
                    _ => {
                        return Err(TypeError {
                            message: "Chan requires 1 type argument, e.g. Chan[int]()".into(),
                            span,
                        });
                    }
                }
            } else {
                return Err(TypeError {
                    message: format!("Chan expects 1 type argument, got {}", type_args.len()),
                    span,
                });
            };
            validate_chan_elem(&inner, span)?;
            if let Some(cap_arg) = args.first() {
                let ct = self.check_expr(cap_arg, Some(&Type::Int))?;
                if ct != Type::Int {
                    return Err(TypeError {
                        message: format!(
                            "Chan[T](cap) expects 'int' capacity, found '{}'",
                            ct.display_name()
                        ),
                        span: cap_arg.span,
                    });
                }
            }
            return Ok(Type::Chan(Box::new(inner)));
        }
        if callee == "null_ptr" {
            if !args.is_empty() {
                return Err(TypeError {
                    message: "null_ptr() takes no arguments".into(),
                    span,
                });
            }
            return match expected {
                Some(Type::Ptr(inner)) => Ok(Type::Ptr(inner.clone())),
                _ => Err(TypeError {
                    message: "cannot infer type of null_ptr(); write e.g. 'let ptr[u8] p = null_ptr()'".into(),
                    span,
                }),
            };
        }
        if callee == "abs" {
            if args.len() != 1 {
                return Err(TypeError {
                    message: "abs(x) expects 1 argument".into(),
                    span,
                });
            }
            let exp_num = expected.filter(|t| t.is_numeric());
            let xt = self.check_expr(&args[0], exp_num)?;
            if !xt.is_numeric() {
                return Err(TypeError {
                    message: format!("abs(x) requires a numeric type, found '{}'", xt.display_name()),
                    span: args[0].span,
                });
            }
            return Ok(xt);
        }
        if callee == "min" || callee == "max" {
            if args.len() != 2 {
                return Err(TypeError {
                    message: format!("{}(a, b) expects 2 arguments", callee),
                    span,
                });
            }
            let exp_num = expected.filter(|t| t.is_numeric());
            let (lt, rt) = if (matches!(args[0].kind, ExprKind::Int(_))
                && !matches!(args[1].kind, ExprKind::Int(_)))
                || (matches!(args[0].kind, ExprKind::Float(_))
                    && !matches!(args[1].kind, ExprKind::Float(_)))
            {
                let rt = self.check_expr(&args[1], exp_num)?;
                let lt = self.check_expr(&args[0], Some(&rt))?;
                (lt, rt)
            } else {
                let lt = self.check_expr(&args[0], exp_num)?;
                let rt = self.check_expr(&args[1], Some(&lt))?;
                (lt, rt)
            };
            if !lt.is_numeric()
                || (!self.types_compatible(&lt, &rt, &args[1])
                    && !self.types_compatible(&rt, &lt, &args[0]))
            {
                return Err(TypeError {
                    message: format!(
                        "{}(a, b) expects matching numeric types, found '{}' and '{}'",
                        callee,
                        lt.display_name(),
                        rt.display_name()
                    ),
                    span,
                });
            }
            return Ok(lt);
        }
        if callee == "ptr_of" {
            if self.unsafe_depth == 0 {
                return Err(TypeError {
                    message: "ptr_of() requires an 'unsafe ... end' block".into(),
                    span,
                });
            }
            if args.len() != 1 {
                return Err(TypeError {
                    message: "ptr_of(var) expects 1 argument".into(),
                    span,
                });
            }
            if !matches!(
                args[0].kind,
                ExprKind::Ident(_) | ExprKind::FieldAccess { .. } | ExprKind::Index { .. }
            ) {
                return Err(TypeError {
                    message: "ptr_of() expects a variable, field, or array/list element".into(),
                    span: args[0].span,
                });
            }
            let inner_ty = self.check_expr(&args[0], None)?;
            if inner_ty.is_owned(&self.mono.all_structs, &self.mono.all_enums)
                || matches!(inner_ty, Type::Arena | Type::Bytes | Type::Void | Type::Range)
            {
                return Err(TypeError {
                    message: format!(
                        "cannot take raw pointer to managed or special type '{}'",
                        inner_ty.display_name()
                    ),
                    span: args[0].span,
                });
            }
            return Ok(Type::Ptr(Box::new(inner_ty)));
        }
        if args.is_empty()
            && self
                .mono
                .generic_structs
                .contains_key(&(self.module_idx, callee.to_string()))
        {
            return self.check_struct_fields(
                self.module_idx,
                callee,
                type_args,
                &[],
                expected,
                span,
            );
        }
        if args.is_empty()
            && self
                .mono
                .all_structs
                .contains_key(&(self.module_idx, callee.to_string()))
        {
            if !type_args.is_empty() {
                return Err(TypeError {
                    message: format!("struct '{}' is not generic", callee),
                    span,
                });
            }
            let sinfo = self
                .mono
                .all_structs
                .get(&(self.module_idx, callee.to_string()))
                .unwrap();
            if !sinfo.fields.is_empty() {
                return Err(TypeError {
                    message: format!("struct '{}' requires fields when created", callee),
                    span,
                });
            }
            return Ok(Type::Struct {
                module_idx: self.module_idx,
                name: callee.to_string(),
            });
        }

        if self
            .mono
            .generic_fns
            .contains_key(&(self.module_idx, callee.to_string()))
        {
            return self.check_generic_fn_call(
                self.module_idx,
                callee,
                callee,
                type_args,
                args,
                expected,
                span,
            );
        }
        if !type_args.is_empty() {
            return Err(TypeError {
                message: format!("function '{}' is not generic", callee),
                span,
            });
        }

        if let Some((scope_idx, info)) = self.lookup_var_with_depth(callee) {
            let info = info.clone();
            if let Type::Fn { params, ret } = info.ty.clone() {
                if !type_args.is_empty() {
                    return Err(TypeError {
                        message: format!("closure '{}' does not take generic type arguments", callee),
                        span,
                    });
                }
                if info.moved {
                    return Err(TypeError {
                        message: format!("use of moved variable '{}'", callee),
                        span,
                    });
                }
                self.record_lambda_capture(callee, scope_idx, &info, span)?;
                return self.check_fn_value_call(callee, &params, &ret, args, span);
            }
        }
        let sig = self
            .mono
            .all_functions
            .get(&(self.module_idx, callee.to_string()))
            .or_else(|| self.builtins.get(callee))
            .ok_or_else(|| TypeError {
                message: format!("unknown function '{}'", callee),
                span,
            })?
            .clone();
        self.check_call_args(callee, &sig, args, span)
    }

    fn check_fn_value_call(
        &mut self,
        label: &str,
        params: &[Type],
        ret: &Type,
        args: &[Expr],
        span: Span,
    ) -> Result<Type, TypeError> {
        if args.len() != params.len() {
            return Err(TypeError {
                message: format!(
                    "function '{}' expects {} argument(s), got {}",
                    label,
                    params.len(),
                    args.len()
                ),
                span,
            });
        }
        for (i, (arg, pty)) in args.iter().zip(params.iter()).enumerate() {
            let got = self.check_expr(arg, Some(pty))?;
            if !self.types_compatible(pty, &got, arg) {
                return Err(TypeError {
                    message: format!(
                        "argument {} to '{}': expected '{}', found '{}'",
                        i + 1,
                        label,
                        pty.display_name(),
                        got.display_name()
                    ),
                    span: arg.span,
                });
            }
        }
        Ok(ret.clone())
    }

    fn check_call_expr(
        &mut self,
        callee: &Expr,
        args: &[Expr],
        span: Span,
    ) -> Result<Type, TypeError> {
        let cty = self.check_expr(callee, None)?;
        match cty {
            Type::Fn { params, ret } => {
                self.check_fn_value_call("<closure>", &params, &ret, args, span)
            }
            other => Err(TypeError {
                message: format!("cannot call value of type '{}'", other.display_name()),
                span,
            }),
        }
    }

    fn check_lambda(
        &mut self,
        params: &[LambdaParam],
        body: &[Stmt],
        is_expr_body: bool,
        expected: Option<&Type>,
        span: Span,
    ) -> Result<Type, TypeError> {
        let (exp_params, exp_ret): (Option<&[Type]>, Option<&Type>) = match expected {
            Some(Type::Fn { params: ep, ret: er }) => (Some(ep.as_slice()), Some(er.as_ref())),
            _ => (None, None),
        };
        self.check_lambda_with_hint(params, body, is_expr_body, exp_params, exp_ret, span)
    }

    fn check_lambda_with_hint(
        &mut self,
        params: &[LambdaParam],
        body: &[Stmt],
        is_expr_body: bool,
        exp_params: Option<&[Type]>,
        exp_ret: Option<&Type>,
        span: Span,
    ) -> Result<Type, TypeError> {
        if let Some(ep) = exp_params {
            if ep.len() != params.len() {
                return Err(TypeError {
                    message: format!(
                        "closure expects {} parameter(s), got {}",
                        ep.len(),
                        params.len()
                    ),
                    span,
                });
            }
        }

        let mut resolved_params: Vec<(String, ParamMode, Type)> = Vec::with_capacity(params.len());
        for (i, p) in params.iter().enumerate() {
            if self.imports.contains_key(&p.name) {
                return Err(TypeError {
                    message: format!(
                        "parameter '{}' shadows imported module '{}'",
                        p.name, p.name
                    ),
                    span: p.span,
                });
            }
            if resolved_params.iter().any(|(n, _, _)| n == &p.name) {
                return Err(TypeError {
                    message: format!("duplicate parameter name '{}' in closure", p.name),
                    span: p.span,
                });
            }
            let pty = if let Some(te) = &p.ty {
                let t = self.resolve_type(te, p.span)?;
                ensure_no_trait(&t, p.span)?;
                if let Some(ep) = exp_params {
                    if ep[i] != t {
                        return Err(TypeError {
                            message: format!(
                                "closure parameter '{}' type mismatch: expected '{}', found '{}'",
                                p.name,
                                ep[i].display_name(),
                                t.display_name()
                            ),
                            span: p.span,
                        });
                    }
                }
                t
            } else if let Some(ep) = exp_params {
                ep[i].clone()
            } else {
                return Err(TypeError {
                    message: format!(
                        "cannot infer type for closure parameter '{}'; add a type like (int {}) => ...",
                        p.name, p.name
                    ),
                    span: p.span,
                });
            };
            resolved_params.push((p.name.clone(), p.mode, pty));
        }

        let outer_scope_top = self.scopes.len();
        self.push_scope();
        let depth = self.scopes.len() - 1;
        for (pname, pmode, pty) in &resolved_params {
            self.scopes.last_mut().unwrap().insert(
                pname.clone(),
                VarInfo {
                    ty: pty.clone(),
                    param_mode: Some(*pmode),
                    moved: false,
                    scope_depth: depth,
                    arena_depth: None,
                    arena_gen: 0,
                    arena_source: None,
                },
            );
        }

        let prev_ret = self.current_return.take();
        let prev_loop_depth = self.loop_depth;
        self.loop_depth = 0;

        let infer_ret = if !is_expr_body && exp_ret.is_none() {
            Some(None)
        } else {
            None
        };
        if let Some(er) = exp_ret {
            if !is_expr_body || matches!(er, Type::Result(_)) {
                self.current_return = Some(er.clone());
            }
        }
        self.active_lambdas.push(ActiveLambda {
            outer_scope_top,
            infer_ret,
            used_try: None,
            captures: Vec::new(),
            seen: HashSet::new(),
        });

        let final_ret_res: Result<Type, TypeError> = if is_expr_body {
            match &body[0] {
                Stmt::Expr { expr, .. } => {
                    let rt = self.check_expr(expr, exp_ret)?;
                    if self.expr_arena_origin(expr).is_some() {
                        Err(TypeError {
                            message: "cannot return arena-allocated bytes from a closure".into(),
                            span: expr.span,
                        })
                    } else if let Some(er) = exp_ret {
                        if *er == Type::Void {
                            Ok(Type::Void)
                        } else if !self.types_compatible(er, &rt, expr) {
                            Err(TypeError {
                                message: format!(
                                    "closure return type mismatch: expected '{}', found '{}'",
                                    er.display_name(),
                                    rt.display_name()
                                ),
                                span: expr.span,
                            })
                        } else {
                            self.consume_if_owned_ident(expr, er)?;
                            Ok(er.clone())
                        }
                    } else {
                        self.consume_if_owned_ident(expr, &rt)?;
                        Ok(rt)
                    }
                }
                _ => Ok(Type::Void),
            }
        } else {
            let mut guaranteed_return = false;
            let mut body_err: Option<TypeError> = None;
            for stmt in body {
                match self.check_stmt(stmt) {
                    Ok(r) => {
                        if r {
                            guaranteed_return = true;
                        }
                    }
                    Err(e) => {
                        body_err = Some(e);
                        break;
                    }
                }
            }
            if let Some(e) = body_err {
                Err(e)
            } else {
                let ret_ty = if let Some(er) = exp_ret {
                    er.clone()
                } else {
                    self.active_lambdas
                        .last()
                        .and_then(|l| l.infer_ret.as_ref().and_then(|x| x.clone()))
                        .unwrap_or(Type::Void)
                };
                if ret_ty != Type::Void && !guaranteed_return {
                    Err(TypeError {
                        message: format!(
                            "closure must return a '{}' on all paths",
                            ret_ty.display_name()
                        ),
                        span,
                    })
                } else {
                    Ok(ret_ty)
                }
            }
        };

        let lam_state = self.active_lambdas.pop().unwrap();
        self.pop_scope();
        self.current_return = prev_ret;
        self.loop_depth = prev_loop_depth;

        let ret_ty = final_ret_res?;
        if let Some(try_span) = lam_state.used_try {
            if !matches!(ret_ty, Type::Result(_)) {
                return Err(TypeError {
                    message: "the '?' operator can only be used inside a function returning 'Result[...]'".into(),
                    span: try_span,
                });
            }
        }
        let param_types: Vec<Type> = resolved_params.iter().map(|(_, _, t)| t.clone()).collect();
        self.closures.insert(
            (span.line, span.col),
            ClosureMeta {
                captures: lam_state.captures,
                params: resolved_params,
                ret: ret_ty.clone(),
            },
        );
        Ok(Type::Fn {
            params: param_types,
            ret: Box::new(ret_ty),
        })
    }

    fn check_try(
        &mut self,
        inner: &Expr,
        expected: Option<&Type>,
        span: Span,
    ) -> Result<Type, TypeError> {
        let enclosing_ret = self.current_return.clone();
        if !matches!(enclosing_ret, Some(Type::Result(_))) {
            let can_infer_lam = self
                .active_lambdas
                .last()
                .is_some_and(|l| l.infer_ret.is_some());
            if can_infer_lam {
                let lam = self.active_lambdas.last_mut().unwrap();
                if lam.used_try.is_none() {
                    lam.used_try = Some(span);
                }
            } else {
                return Err(TypeError {
                    message: "the '?' operator can only be used inside a function returning 'Result[...]'".into(),
                    span,
                });
            }
        }
        let inner_expected = expected.map(|t| Type::Result(Box::new(t.clone())));
        let inner_ty = self.check_expr(inner, inner_expected.as_ref())?;
        match inner_ty {
            Type::Result(val_ty) => {
                self.consume_if_owned_ident(inner, &Type::Result(val_ty.clone()))?;
                Ok(*val_ty)
            }
            Type::Str => {
                if let Some(exp_ty) = expected {
                    if exp_ty.is_numeric() {
                        return Ok(exp_ty.clone());
                    }
                }
                Err(TypeError {
                    message: "the '?' operator can only be used on 'Result[...]' values (or 'str' when a numeric variable type like 'int' or 'f64' is given)".into(),
                    span,
                })
            }
            other => Err(TypeError {
                message: format!(
                    "the '?' operator requires a 'Result[...]' value, found '{}'",
                    other.display_name()
                ),
                span,
            }),
        }
    }

    fn check_await(
        &mut self,
        inner: &Expr,
        expected: Option<&Type>,
        span: Span,
    ) -> Result<Type, TypeError> {
        let fut_expected = expected.map(|t| Type::Future(Box::new(t.clone())));
        let it = self.check_expr(inner, fut_expected.as_ref())?;
        match it {
            Type::Future(val_ty) => {
                self.consume_if_owned_ident(inner, &Type::Future(val_ty.clone()))?;
                Ok(*val_ty)
            }
            other => Err(TypeError {
                message: format!(
                    "'await' expects a 'Future[...]' value, found '{}'",
                    other.display_name()
                ),
                span,
            }),
        }
    }

    fn resolve_generic_fn_inst<'b>(
        &mut self,
        target_mod: usize,
        display_name: &str,
        base_name: &str,
        type_args: &[TypeExpr],
        args: &'b [Expr],
        expected: Option<&Type>,
        span: Span,
    ) -> Result<(String, FnSig, Vec<(&'b Expr, Type)>), TypeError> {
        let template = self
            .mono
            .generic_fns
            .get(&(target_mod, base_name.to_string()))
            .unwrap()
            .clone();
        if args.len() != template.params.len() {
            return Err(TypeError {
                message: format!(
                    "function '{}' expects {} argument(s), got {}",
                    display_name,
                    template.params.len(),
                    args.len()
                ),
                span,
            });
        }

        if !type_args.is_empty() {
            let mut resolved_args = Vec::with_capacity(type_args.len());
            for ta in type_args {
                resolved_args.push(self.resolve_type(ta, span)?);
            }
            let inst_name = self
                .mono
                .instantiate_fn(target_mod, base_name, resolved_args, span)?;
            let sig = self
                .mono
                .all_functions
                .get(&(target_mod, inst_name.clone()))
                .unwrap()
                .clone();
            let mut pre = Vec::with_capacity(args.len());
            for (arg, (_, _, pty)) in args.iter().zip(sig.params.iter()) {
                let exp = if matches!(pty, Type::Trait { .. }) {
                    None
                } else {
                    Some(pty)
                };
                let aty = self.check_expr(arg, exp)?;
                pre.push((arg, aty));
            }
            return Ok((inst_name, sig, pre));
        }

        let tp_set: HashSet<String> = template.type_params.iter().cloned().collect();
        let mut bindings: HashMap<String, Type> = HashMap::new();
        let mut pre = Vec::with_capacity(args.len());
        let mod_imports = self.mono.module_imports[target_mod].clone();
        if let (Some(exp), Some(ret_te)) = (expected, &template.return_type) {
            unify_type_expr(
                ret_te,
                exp,
                target_mod,
                &mod_imports,
                &tp_set,
                &mut bindings,
                &self.mono.struct_origins,
                &self.mono.enum_origins,
            );
        }
        for (arg, pdecl) in args.iter().zip(template.params.iter()) {
            let aty = if let ExprKind::Lambda {
                params: lparams,
                body: lbody,
                is_expr_body,
                span: lspan,
            } = &arg.kind
            {
                if let TypeExpr::Fn { params: fp, ret: fr } = &pdecl.ty {
                    let resolved_fp: Option<Vec<Type>> = fp
                        .iter()
                        .map(|t| {
                            self.try_resolve_partial_type(
                                t,
                                target_mod,
                                &mod_imports,
                                &tp_set,
                                &bindings,
                                arg.span,
                            )
                        })
                        .collect();
                    if let Some(ep) = resolved_fp {
                        let exp_ret = fr.as_ref().and_then(|r| {
                            self.try_resolve_partial_type(
                                r,
                                target_mod,
                                &mod_imports,
                                &tp_set,
                                &bindings,
                                arg.span,
                            )
                        });
                        let lt = self.check_lambda_with_hint(
                            lparams,
                            lbody,
                            *is_expr_body,
                            Some(&ep),
                            exp_ret.as_ref(),
                            *lspan,
                        )?;
                        self.expr_types.insert((arg.span.line, arg.span.col), lt.clone());
                        lt
                    } else {
                        self.check_expr(arg, None)?
                    }
                } else {
                    self.check_expr(arg, None)?
                }
            } else {
                let exp_arg = self.try_resolve_partial_type(
                    &pdecl.ty,
                    target_mod,
                    &mod_imports,
                    &tp_set,
                    &bindings,
                    arg.span,
                );
                self.check_expr(arg, exp_arg.as_ref())?
            };
            unify_type_expr(
                &pdecl.ty,
                &aty,
                target_mod,
                &mod_imports,
                &tp_set,
                &mut bindings,
                &self.mono.struct_origins,
                &self.mono.enum_origins,
            );
            pre.push((arg, aty));
        }

        let mut resolved_args = Vec::with_capacity(template.type_params.len());
        for tp in &template.type_params {
            let ty = bindings.get(tp).cloned().ok_or_else(|| TypeError {
                message: format!(
                    "cannot infer type argument '{}' for '{}'; call it as {}[...](...)",
                    tp, display_name, display_name
                ),
                span,
            })?;
            resolved_args.push(ty);
        }

        let inst_name = self
            .mono
            .instantiate_fn(target_mod, base_name, resolved_args, span)?;
        let sig = self
            .mono
            .all_functions
            .get(&(target_mod, inst_name.clone()))
            .unwrap()
            .clone();
        Ok((inst_name, sig, pre))
    }

    fn try_resolve_partial_type(
        &mut self,
        te: &TypeExpr,
        module_idx: usize,
        imports: &HashMap<String, usize>,
        tp_set: &HashSet<String>,
        bindings: &HashMap<String, Type>,
        span: Span,
    ) -> Option<Type> {
        match te {
            TypeExpr::Named(n) if tp_set.contains(n) => bindings.get(n).cloned(),
            TypeExpr::List(inner) => Some(Type::List(Box::new(self.try_resolve_partial_type(
                inner, module_idx, imports, tp_set, bindings, span,
            )?))),
            TypeExpr::Array(inner, len) => Some(Type::Array(
                Box::new(self.try_resolve_partial_type(
                    inner, module_idx, imports, tp_set, bindings, span,
                )?),
                *len,
            )),
            TypeExpr::Map(k, v) => Some(Type::Map(
                Box::new(self.try_resolve_partial_type(
                    k, module_idx, imports, tp_set, bindings, span,
                )?),
                Box::new(self.try_resolve_partial_type(
                    v, module_idx, imports, tp_set, bindings, span,
                )?),
            )),
            TypeExpr::Ptr(inner) => Some(Type::Ptr(Box::new(self.try_resolve_partial_type(
                inner, module_idx, imports, tp_set, bindings, span,
            )?))),
            TypeExpr::Thread(inner) => Some(Type::Thread(Box::new(
                self.try_resolve_partial_type(
                    inner, module_idx, imports, tp_set, bindings, span,
                )?,
            ))),
            TypeExpr::Future(inner) => Some(Type::Future(Box::new(
                self.try_resolve_partial_type(
                    inner, module_idx, imports, tp_set, bindings, span,
                )?,
            ))),
            TypeExpr::Chan(inner) => Some(Type::Chan(Box::new(self.try_resolve_partial_type(
                inner, module_idx, imports, tp_set, bindings, span,
            )?))),
            TypeExpr::Mutex(inner) => Some(Type::Mutex(Box::new(
                self.try_resolve_partial_type(
                    inner, module_idx, imports, tp_set, bindings, span,
                )?,
            ))),
            TypeExpr::RwLock(inner) => Some(Type::RwLock(Box::new(
                self.try_resolve_partial_type(
                    inner, module_idx, imports, tp_set, bindings, span,
                )?,
            ))),
            TypeExpr::Result(inner) => Some(Type::Result(Box::new(
                self.try_resolve_partial_type(
                    inner, module_idx, imports, tp_set, bindings, span,
                )?,
            ))),
            TypeExpr::Fn { params, ret } => {
                let mut ps = Vec::with_capacity(params.len());
                for p in params {
                    ps.push(self.try_resolve_partial_type(
                        p, module_idx, imports, tp_set, bindings, span,
                    )?);
                }
                let r = match ret {
                    Some(rt) => self.try_resolve_partial_type(
                        rt, module_idx, imports, tp_set, bindings, span,
                    )?,
                    None => Type::Void,
                };
                Some(Type::Fn {
                    params: ps,
                    ret: Box::new(r),
                })
            }
            TypeExpr::Generic { args, .. } => {
                for a in args {
                    self.try_resolve_partial_type(a, module_idx, imports, tp_set, bindings, span)?;
                }
                resolve_type_for_module(te, span, module_idx, imports, &mut self.mono).ok()
            }
            _ => resolve_type_for_module(te, span, module_idx, imports, &mut self.mono).ok(),
        }
    }

    fn check_generic_fn_call(
        &mut self,
        target_mod: usize,
        display_name: &str,
        base_name: &str,
        type_args: &[TypeExpr],
        args: &[Expr],
        expected: Option<&Type>,
        span: Span,
    ) -> Result<Type, TypeError> {
        let (inst_name, sig, prechecked_args) = self.resolve_generic_fn_inst(
            target_mod,
            display_name,
            base_name,
            type_args,
            args,
            expected,
            span,
        )?;
        for ((arg, arg_ty), (pname, mode, pty)) in
            prechecked_args.iter().zip(sig.params.iter())
        {
            if let Type::Trait {
                module_idx: tmod,
                name: tname,
            } = pty
            {
                match arg_ty {
                    Type::Trait {
                        module_idx: amod,
                        name: aname,
                    } if amod == tmod && aname == tname => {}
                    Type::Struct {
                        module_idx: smod,
                        name: sname,
                    } => {
                        let sinfo = self.mono.all_structs.get(&(*smod, sname.clone())).unwrap();
                        if !sinfo.traits.contains(&(*tmod, tname.clone())) {
                            return Err(TypeError {
                                message: format!(
                                    "argument '{}' to '{}': struct '{}' does not implement trait '{}'",
                                    pname, display_name, sname, tname
                                ),
                                span: arg.span,
                            });
                        }
                    }
                    _ => {
                        return Err(TypeError {
                            message: format!(
                                "argument '{}' to '{}': expected trait '{}', found '{}'",
                                pname,
                                display_name,
                                tname,
                                arg_ty.display_name()
                            ),
                            span: arg.span,
                        });
                    }
                }
                match mode {
                    ParamMode::Read => {}
                    ParamMode::Mut => self.ensure_mutable_lvalue(arg, arg.span)?,
                    ParamMode::Take => self.consume_if_owned_ident(arg, arg_ty)?,
                }
                continue;
            }
            if !self.types_compatible(pty, arg_ty, arg) {
                return Err(TypeError {
                    message: format!(
                        "argument '{}' to '{}': expected '{}', found '{}'",
                        pname,
                        display_name,
                        pty.display_name(),
                        arg_ty.display_name()
                    ),
                    span: arg.span,
                });
            }
            match mode {
                ParamMode::Read => {}
                ParamMode::Mut => self.ensure_mutable_lvalue(arg, arg.span)?,
                ParamMode::Take => self.consume_if_owned_ident(arg, pty)?,
            }
        }
        self.module_calls
            .insert((span.line, span.col), (target_mod, inst_name));
        if sig.is_async {
            for ((arg, _), (pname, mode, pty)) in prechecked_args.iter().zip(sig.params.iter()) {
                self.check_async_arg_safety(
                    "calling async fn",
                    display_name,
                    *mode,
                    pname,
                    pty,
                    arg,
                )?;
            }
            return Ok(Type::Future(Box::new(sig.return_type)));
        }
        Ok(sig.return_type)
    }

    fn check_method_call(
        &mut self,
        object: &Expr,
        method: &str,
        type_args: &[TypeExpr],
        args: &[Expr],
        expected: Option<&Type>,
        span: Span,
    ) -> Result<Type, TypeError> {
        if let ExprKind::Ident(alias) = &object.kind {
            if self.lookup_var(alias).is_none() {
                if let Some(&target_idx) = self.imports.get(alias) {
                    if args.is_empty()
                        && self
                            .mono
                            .generic_structs
                            .contains_key(&(target_idx, method.to_string()))
                    {
                        let ty = self.check_struct_fields(
                            target_idx,
                            method,
                            type_args,
                            &[],
                            expected,
                            span,
                        )?;
                        if let Type::Struct { name, .. } = &ty {
                            self.module_calls
                                .insert((span.line, span.col), (target_idx, name.clone()));
                        }
                        return Ok(ty);
                    }
                    if args.is_empty()
                        && self
                            .mono
                            .all_structs
                            .contains_key(&(target_idx, method.to_string()))
                    {
                        if !type_args.is_empty() {
                            return Err(TypeError {
                                message: format!("struct '{}.{}' is not generic", alias, method),
                                span,
                            });
                        }
                        let sinfo = self
                            .mono
                            .all_structs
                            .get(&(target_idx, method.to_string()))
                            .unwrap();
                        if !sinfo.fields.is_empty() {
                            return Err(TypeError {
                                message: format!(
                                    "struct '{}.{}' requires fields when created",
                                    alias, method
                                ),
                                span,
                            });
                        }
                        self.module_calls
                            .insert((span.line, span.col), (target_idx, method.to_string()));
                        return Ok(Type::Struct {
                            module_idx: target_idx,
                            name: method.to_string(),
                        });
                    }

                    if self
                        .mono
                        .generic_fns
                        .contains_key(&(target_idx, method.to_string()))
                    {
                        return self.check_generic_fn_call(
                            target_idx,
                            &format!("{}.{}", alias, method),
                            method,
                            type_args,
                            args,
                            expected,
                            span,
                        );
                    }
                    if !type_args.is_empty() {
                        return Err(TypeError {
                            message: format!("function '{}.{}' is not generic", alias, method),
                            span,
                        });
                    }

                    let sig = self
                        .mono
                        .all_functions
                        .get(&(target_idx, method.to_string()))
                        .ok_or_else(|| TypeError {
                            message: format!("module '{}' has no function '{}'", alias, method),
                            span,
                        })?
                        .clone();
                    let ret = self.check_call_args(
                        &format!("{}.{}", alias, method),
                        &sig,
                        args,
                        span,
                    )?;
                    self.module_calls
                        .insert((span.line, span.col), (target_idx, method.to_string()));
                    return Ok(ret);
                }
            }
        }

        if !type_args.is_empty() {
            return Err(TypeError {
                message: format!("method '.{}' does not take generic type arguments", method),
                span,
            });
        }

        match self.try_resolve_enum_qualifier(object) {
            Some(EnumQualifier::Concrete(emod, ename)) => {
                return self.check_enum_variant_call(emod, &ename, method, args, span);
            }
            Some(EnumQualifier::Generic {
                mod_idx,
                base_name,
                type_args: qargs,
            }) => {
                return self.check_generic_enum_variant(
                    mod_idx,
                    &base_name,
                    &qargs,
                    method,
                    args,
                    expected,
                    span,
                );
            }
            None => {}
        }

        let obj_ty = self.check_expr(object, None)?;
        match (&obj_ty, method) {
            (Type::Arena, "bytes") => {
                if args.len() != 1 {
                    return Err(TypeError {
                        message: "arena.bytes(size) expects 1 argument".into(),
                        span,
                    });
                }
                let sz = self.check_expr(&args[0], Some(&Type::Int))?;
                if !sz.is_integer() {
                    return Err(TypeError {
                        message: "arena.bytes(size) expects an integer size".into(),
                        span: args[0].span,
                    });
                }
                Ok(Type::Bytes)
            }
            (Type::Arena, "reset") => {
                if !args.is_empty() {
                    return Err(TypeError {
                        message: "arena.reset() takes no arguments".into(),
                        span,
                    });
                }
                if let ExprKind::Ident(aname) = &object.kind {
                    if let Some(ainfo) = self.lookup_var_mut(aname) {
                        ainfo.arena_gen += 1;
                    }
                }
                Ok(Type::Void)
            }
            (Type::Bytes, "as_ptr") => {
                if self.unsafe_depth == 0 {
                    return Err(TypeError {
                        message: "bytes.as_ptr() requires an 'unsafe ... end' block".into(),
                        span,
                    });
                }
                if !args.is_empty() {
                    return Err(TypeError {
                        message: ".as_ptr() takes no arguments".into(),
                        span,
                    });
                }
                Ok(Type::Ptr(Box::new(Type::U8)))
            }
            (Type::Ptr(inner), "read") => {
                if self.unsafe_depth == 0 {
                    return Err(TypeError {
                        message: "ptr.read() requires an 'unsafe ... end' block".into(),
                        span,
                    });
                }
                if !args.is_empty() {
                    return Err(TypeError {
                        message: ".read() takes no arguments".into(),
                        span,
                    });
                }
                Ok(*inner.clone())
            }
            (Type::Ptr(inner), "write") => {
                if self.unsafe_depth == 0 {
                    return Err(TypeError {
                        message: "ptr.write(val) requires an 'unsafe ... end' block".into(),
                        span,
                    });
                }
                if args.len() != 1 {
                    return Err(TypeError {
                        message: ".write(val) expects 1 argument".into(),
                        span,
                    });
                }
                let vt = self.check_expr(&args[0], Some(inner))?;
                if !self.types_compatible(inner, &vt, &args[0]) {
                    return Err(TypeError {
                        message: format!(
                            ".write(val) expected '{}', found '{}'",
                            inner.display_name(),
                            vt.display_name()
                        ),
                        span: args[0].span,
                    });
                }
                Ok(Type::Void)
            }
            (Type::Ptr(inner), "offset") => {
                if self.unsafe_depth == 0 {
                    return Err(TypeError {
                        message: "ptr.offset(n) requires an 'unsafe ... end' block".into(),
                        span,
                    });
                }
                if args.len() != 1 {
                    return Err(TypeError {
                        message: ".offset(n) expects 1 argument".into(),
                        span,
                    });
                }
                let nt = self.check_expr(&args[0], Some(&Type::Int))?;
                if !nt.is_integer() {
                    return Err(TypeError {
                        message: format!(
                            ".offset(n) expects an integer offset, found '{}'",
                            nt.display_name()
                        ),
                        span: args[0].span,
                    });
                }
                Ok(Type::Ptr(inner.clone()))
            }
            (Type::Ptr(_), "is_null") => {
                if !args.is_empty() {
                    return Err(TypeError {
                        message: ".is_null() takes no arguments".into(),
                        span,
                    });
                }
                Ok(Type::Bool)
            }
            (Type::Bytes, "len")
            | (Type::Str, "len")
            | (Type::List(_), "len")
            | (Type::Array(_, _), "len")
            | (Type::Map(_, _), "len") => {
                if !args.is_empty() {
                    return Err(TypeError {
                        message: ".len() takes no arguments".into(),
                        span,
                    });
                }
                Ok(Type::Int)
            }
            (Type::Map(k_ty, _), "contains") => {
                if args.len() != 1 {
                    return Err(TypeError {
                        message: ".contains(key) expects 1 argument".into(),
                        span,
                    });
                }
                self.check_map_key_expr(&args[0], k_ty, ".contains(key) key mismatch")?;
                Ok(Type::Bool)
            }
            (Type::Map(k_ty, v_ty), "get") => {
                if args.len() != 1 {
                    return Err(TypeError {
                        message: ".get(key) expects 1 argument".into(),
                        span,
                    });
                }
                self.check_map_key_expr(&args[0], k_ty, ".get(key) key mismatch")?;
                Ok(Type::Result(v_ty.clone()))
            }
            (Type::Map(k_ty, _), "remove") => {
                self.ensure_mutable_lvalue(object, span)?;
                if args.len() != 1 {
                    return Err(TypeError {
                        message: ".remove(key) expects 1 argument".into(),
                        span,
                    });
                }
                self.check_map_key_expr(&args[0], k_ty, ".remove(key) key mismatch")?;
                Ok(Type::Bool)
            }
            (Type::Map(k_ty, _), "keys") => {
                if !args.is_empty() {
                    return Err(TypeError {
                        message: ".keys() takes no arguments".into(),
                        span,
                    });
                }
                Ok(Type::List(k_ty.clone()))
            }
            (Type::Map(_, v_ty), "values") => {
                if !args.is_empty() {
                    return Err(TypeError {
                        message: ".values() takes no arguments".into(),
                        span,
                    });
                }
                Ok(Type::List(v_ty.clone()))
            }
            (Type::Str, "trim") => {
                if !args.is_empty() {
                    return Err(TypeError {
                        message: ".trim() takes no arguments".into(),
                        span,
                    });
                }
                Ok(Type::Str)
            }
            (Type::Str, "split") => {
                if args.len() != 1 {
                    return Err(TypeError {
                        message: ".split(sep) expects 1 argument".into(),
                        span,
                    });
                }
                let st = self.check_expr(&args[0], Some(&Type::Str))?;
                if st != Type::Str {
                    return Err(TypeError {
                        message: format!(
                            ".split(sep) expects str separator, found '{}'",
                            st.display_name()
                        ),
                        span: args[0].span,
                    });
                }
                Ok(Type::List(Box::new(Type::Str)))
            }
            (Type::Str, "contains") | (Type::Str, "starts_with") | (Type::Str, "ends_with") => {
                if args.len() != 1 {
                    return Err(TypeError {
                        message: format!(".{}(sub) expects 1 argument", method),
                        span,
                    });
                }
                let st = self.check_expr(&args[0], Some(&Type::Str))?;
                if st != Type::Str {
                    return Err(TypeError {
                        message: format!(
                            ".{}(sub) expects str argument, found '{}'",
                            method,
                            st.display_name()
                        ),
                        span: args[0].span,
                    });
                }
                Ok(Type::Bool)
            }
            (Type::Str, "slice") => {
                if args.len() != 2 {
                    return Err(TypeError {
                        message: ".slice(start, end) expects 2 arguments".into(),
                        span,
                    });
                }
                let s0 = self.check_expr(&args[0], Some(&Type::Int))?;
                let s1 = self.check_expr(&args[1], Some(&Type::Int))?;
                if !s0.is_integer() || !s1.is_integer() {
                    return Err(TypeError {
                        message: ".slice(start, end) expects integer bounds".into(),
                        span,
                    });
                }
                Ok(Type::Str)
            }
            (Type::Str, "to_int") => {
                if !args.is_empty() {
                    return Err(TypeError {
                        message: ".to_int() takes no arguments".into(),
                        span,
                    });
                }
                Ok(Type::Result(Box::new(Type::Int)))
            }
            (ty, "to_str") if ty.is_integer() => {
                if !args.is_empty() {
                    return Err(TypeError {
                        message: ".to_str() takes no arguments".into(),
                        span,
                    });
                }
                Ok(Type::Str)
            }
            (Type::List(inner), "push") => {
                self.ensure_mutable_lvalue(object, span)?;
                if args.len() != 1 {
                    return Err(TypeError {
                        message: ".push(item) expects 1 argument".into(),
                        span,
                    });
                }
                let item_ty = self.check_expr(&args[0], Some(inner))?;
                if !self.types_compatible(inner, &item_ty, &args[0]) {
                    return Err(TypeError {
                        message: format!(
                            "cannot push '{}' into 'list[{}]'",
                            item_ty.display_name(),
                            inner.display_name()
                        ),
                        span: args[0].span,
                    });
                }
                self.consume_if_owned_ident(&args[0], inner)?;
                Ok(Type::Void)
            }
            (Type::List(inner), "pop") => {
                self.ensure_mutable_lvalue(object, span)?;
                if !args.is_empty() {
                    return Err(TypeError {
                        message: ".pop() takes no arguments".into(),
                        span,
                    });
                }
                Ok(*inner.clone())
            }
            (Type::Result(_), "is_ok") => {
                if !args.is_empty() {
                    return Err(TypeError {
                        message: ".is_ok() takes no arguments".into(),
                        span,
                    });
                }
                Ok(Type::Bool)
            }
            (Type::Result(inner), "unwrap") => {
                if !args.is_empty() {
                    return Err(TypeError {
                        message: ".unwrap() takes no arguments".into(),
                        span,
                    });
                }
                let inner_ty = *inner.clone();
                if inner_ty.is_owned(&self.mono.all_structs, &self.mono.all_enums) {
                    self.consume_if_owned_ident(object, &obj_ty)?;
                }
                Ok(inner_ty)
            }
            (Type::Result(_), "error") => {
                if !args.is_empty() {
                    return Err(TypeError {
                        message: ".error() takes no arguments".into(),
                        span,
                    });
                }
                Ok(Type::Str)
            }
            (Type::Thread(inner), "join") => {
                if !args.is_empty() {
                    return Err(TypeError {
                        message: ".join() takes no arguments".into(),
                        span,
                    });
                }
                self.consume_if_owned_ident(object, &obj_ty)?;
                Ok(*inner.clone())
            }
            (Type::Chan(inner), "send") => {
                if args.len() != 1 {
                    return Err(TypeError {
                        message: ".send(val) expects 1 argument".into(),
                        span,
                    });
                }
                let vt = self.check_expr(&args[0], Some(&inner))?;
                if !self.types_compatible(&inner, &vt, &args[0]) {
                    return Err(TypeError {
                        message: format!(
                            ".send() expects '{}', found '{}'",
                            inner.display_name(),
                            vt.display_name()
                        ),
                        span: args[0].span,
                    });
                }
                self.consume_if_owned_ident(&args[0], &inner)?;
                Ok(Type::Bool)
            }
            (Type::Chan(inner), "recv") | (Type::Chan(inner), "try_recv") => {
                if !args.is_empty() {
                    return Err(TypeError {
                        message: format!(".{}() takes no arguments", method),
                        span,
                    });
                }
                Ok(Type::Result(inner.clone()))
            }
            (Type::Chan(_), "close") => {
                if !args.is_empty() {
                    return Err(TypeError {
                        message: ".close() takes no arguments".into(),
                        span,
                    });
                }
                Ok(Type::Void)
            }
            (Type::Mutex(inner), "get") | (Type::RwLock(inner), "get") => {
                if !args.is_empty() {
                    return Err(TypeError {
                        message: ".get() takes no arguments".into(),
                        span,
                    });
                }
                Ok((**inner).clone())
            }
            (Type::Mutex(inner), "set") | (Type::RwLock(inner), "set") => {
                if args.len() != 1 {
                    return Err(TypeError {
                        message: ".set(val) expects 1 argument".into(),
                        span,
                    });
                }
                let vt = self.check_expr(&args[0], Some(&inner))?;
                if !self.types_compatible(&inner, &vt, &args[0]) {
                    return Err(TypeError {
                        message: format!(
                            ".set() expects '{}', found '{}'",
                            inner.display_name(),
                            vt.display_name()
                        ),
                        span: args[0].span,
                    });
                }
                self.consume_if_owned_ident(&args[0], &inner)?;
                Ok(Type::Void)
            }
            (Type::Mutex(inner), "lock")
            | (Type::RwLock(inner), "write")
            | (Type::RwLock(inner), "read") => {
                let is_read = method == "read";
                if args.len() != 1 {
                    return Err(TypeError {
                        message: format!(".{}(cb) expects 1 callback argument", method),
                        span,
                    });
                }
                let cb = &args[0];
                if let ExprKind::Lambda {
                    params,
                    body,
                    is_expr_body,
                    span: lspan,
                } = &cb.kind
                {
                    if params.len() != 1 {
                        return Err(TypeError {
                            message: format!(
                                ".{}() callback must take 1 parameter, got {}",
                                method,
                                params.len()
                            ),
                            span: cb.span,
                        });
                    }
                    if is_read && params[0].mode == ParamMode::Mut {
                        return Err(TypeError {
                            message: "cannot use 'mut' parameter in RwLock.read(); use .write() to mutate".into(),
                            span: params[0].span,
                        });
                    }
                    let exp_p = [(**inner).clone()];
                    let lam_ty = self.check_lambda_with_hint(
                        params,
                        body,
                        *is_expr_body,
                        Some(&exp_p),
                        None,
                        *lspan,
                    )?;
                    self.expr_types
                        .insert((cb.span.line, cb.span.col), lam_ty.clone());
                    match lam_ty {
                        Type::Fn { ret, .. } => Ok(*ret),
                        _ => Ok(Type::Void),
                    }
                } else {
                    let cb_ty = self.check_expr(cb, None)?;
                    match cb_ty {
                        Type::Fn { params, ret } => {
                            if params.len() != 1 || params[0] != **inner {
                                return Err(TypeError {
                                    message: format!(
                                        ".{}() expects callback taking '{}', found '{}'",
                                        method,
                                        inner.display_name(),
                                        Type::Fn { params, ret }.display_name()
                                    ),
                                    span: cb.span,
                                });
                            }
                            Ok(*ret)
                        }
                        other => Err(TypeError {
                            message: format!(
                                ".{}() expects a closure or function, found '{}'",
                                method,
                                other.display_name()
                            ),
                            span: cb.span,
                        }),
                    }
                }
            }
            (Type::Struct { module_idx, name }, _) => {
                let sinfo = self
                    .mono
                    .all_structs
                    .get(&(*module_idx, name.clone()))
                    .unwrap()
                    .clone();
                if let Some(msig) = sinfo.methods.iter().find(|m| m.name == method).cloned() {
                    let ret = self.check_receiver_method_call(object, &obj_ty, &msig, args, span)?;
                    self.struct_method_calls.insert(
                        (span.line, span.col),
                        (*module_idx, name.clone(), method.to_string()),
                    );
                    Ok(ret)
                } else if let Some((_, Type::Fn { params, ret })) =
                    sinfo.fields.iter().find(|(fname, _)| fname == method)
                {
                    let label = format!("{}.{}", name, method);
                    self.check_fn_value_call(&label, params, ret, args, span)
                } else {
                    Err(TypeError {
                        message: format!("struct '{}' has no method '{}'", name, method),
                        span,
                    })
                }
            }
            (Type::Trait { module_idx, name }, _) => {
                let msig = self
                    .mono
                    .all_traits
                    .get(&(*module_idx, name.clone()))
                    .and_then(|t| t.methods.iter().find(|m| m.name == method))
                    .cloned()
                    .ok_or_else(|| TypeError {
                        message: format!("trait '{}' has no method '{}'", name, method),
                        span,
                    })?;
                let ret = self.check_receiver_method_call(object, &obj_ty, &msig, args, span)?;
                self.trait_method_calls.insert(
                    (span.line, span.col),
                    (*module_idx, name.clone(), method.to_string()),
                );
                Ok(ret)
            }
            _ => Err(TypeError {
                message: format!(
                    "type '{}' has no method '{}'",
                    obj_ty.display_name(),
                    method
                ),
                span,
            }),
        }
    }

    fn check_receiver_method_call(
        &mut self,
        object: &Expr,
        obj_ty: &Type,
        msig: &MethodSig,
        args: &[Expr],
        span: Span,
    ) -> Result<Type, TypeError> {
        match msig.self_mode {
            ParamMode::Read => {}
            ParamMode::Mut => {
                self.ensure_mutable_lvalue(object, span)?;
            }
            ParamMode::Take => {
                self.consume_if_owned_ident(object, obj_ty)?;
            }
        }
        if args.len() != msig.params.len() {
            return Err(TypeError {
                message: format!(
                    "method '{}' expects {} argument(s), got {}",
                    msig.name,
                    msig.params.len(),
                    args.len()
                ),
                span,
            });
        }
        for (arg, (pname, mode, pty)) in args.iter().zip(msig.params.iter()) {
            let arg_ty = self.check_expr(arg, Some(pty))?;
            if !self.types_compatible(pty, &arg_ty, arg) {
                return Err(TypeError {
                    message: format!(
                        "argument '{}' to '.{}': expected '{}', found '{}'",
                        pname,
                        msig.name,
                        pty.display_name(),
                        arg_ty.display_name()
                    ),
                    span: arg.span,
                });
            }
            match mode {
                ParamMode::Read => {}
                ParamMode::Mut => self.ensure_mutable_lvalue(arg, arg.span)?,
                ParamMode::Take => self.consume_if_owned_ident(arg, pty)?,
            }
        }
        Ok(msig.return_type.clone())
    }

    fn try_resolve_enum_qualifier(&self, expr: &Expr) -> Option<EnumQualifier> {
        match &expr.kind {
            ExprKind::Ident(ename) => {
                if self.lookup_var(ename).is_none() {
                    if self.mono.all_enums.contains_key(&(self.module_idx, ename.clone())) {
                        return Some(EnumQualifier::Concrete(self.module_idx, ename.clone()));
                    }
                    if self.mono.generic_enums.contains_key(&(self.module_idx, ename.clone())) {
                        return Some(EnumQualifier::Generic {
                            mod_idx: self.module_idx,
                            base_name: ename.clone(),
                            type_args: Vec::new(),
                        });
                    }
                }
                None
            }
            ExprKind::GenericRef { name, type_args } => {
                if self.lookup_var(name).is_none()
                    && self
                        .mono
                        .generic_enums
                        .contains_key(&(self.module_idx, name.clone()))
                {
                    return Some(EnumQualifier::Generic {
                        mod_idx: self.module_idx,
                        base_name: name.clone(),
                        type_args: type_args.clone(),
                    });
                }
                None
            }
            ExprKind::FieldAccess {
                object,
                field,
                type_args,
            } => {
                if let ExprKind::Ident(alias) = &object.kind {
                    if self.lookup_var(alias).is_none() {
                        if let Some(&target_idx) = self.imports.get(alias) {
                            if type_args.is_empty()
                                && self.mono.all_enums.contains_key(&(target_idx, field.clone()))
                            {
                                return Some(EnumQualifier::Concrete(target_idx, field.clone()));
                            }
                            if self
                                .mono
                                .generic_enums
                                .contains_key(&(target_idx, field.clone()))
                            {
                                return Some(EnumQualifier::Generic {
                                    mod_idx: target_idx,
                                    base_name: field.clone(),
                                    type_args: type_args.clone(),
                                });
                            }
                        }
                    }
                }
                None
            }
            _ => None,
        }
    }

    fn check_generic_enum_unit(
        &mut self,
        emod: usize,
        base_name: &str,
        type_args: &[TypeExpr],
        variant: &str,
        expected: Option<&Type>,
        span: Span,
    ) -> Result<Type, TypeError> {
        let resolved_args = if !type_args.is_empty() {
            let mut v = Vec::with_capacity(type_args.len());
            for ta in type_args {
                v.push(self.resolve_type(ta, span)?);
            }
            v
        } else {
            let template = self
                .mono
                .generic_enums
                .get(&(emod, base_name.to_string()))
                .unwrap()
                .clone();
            let mut bindings = HashMap::new();
            if let Some(Type::Enum {
                module_idx: em,
                name: en,
            }) = expected
            {
                if let Some((om, ob, oa)) = self.mono.enum_origins.get(&(*em, en.clone())) {
                    if *om == emod && ob == base_name {
                        for (tp, ty) in template.type_params.iter().zip(oa.iter()) {
                            bindings.insert(tp.clone(), ty.clone());
                        }
                    }
                }
            }
            let mut v = Vec::with_capacity(template.type_params.len());
            for tp in &template.type_params {
                let ty = bindings.get(tp).cloned().ok_or_else(|| TypeError {
                    message: format!(
                        "cannot infer type argument '{}' for '{}.{}'; write {}[...].{}",
                        tp, base_name, variant, base_name, variant
                    ),
                    span,
                })?;
                v.push(ty);
            }
            v
        };
        let inst_name = self
            .mono
            .instantiate_enum(emod, base_name, resolved_args, span)?;
        self.check_enum_unit_variant(emod, &inst_name, variant, span)
    }

    fn check_generic_enum_variant(
        &mut self,
        emod: usize,
        base_name: &str,
        type_args: &[TypeExpr],
        variant: &str,
        args: &[Expr],
        expected: Option<&Type>,
        span: Span,
    ) -> Result<Type, TypeError> {
        if !type_args.is_empty() {
            let mut v = Vec::with_capacity(type_args.len());
            for ta in type_args {
                v.push(self.resolve_type(ta, span)?);
            }
            let inst_name = self.mono.instantiate_enum(emod, base_name, v, span)?;
            return self.check_enum_variant_call(emod, &inst_name, variant, args, span);
        }
        let template = self
            .mono
            .generic_enums
            .get(&(emod, base_name.to_string()))
            .unwrap()
            .clone();
        let vdecl = template
            .variants
            .iter()
            .find(|v| v.name == variant)
            .ok_or_else(|| TypeError {
                message: format!("enum '{}' has no variant '{}'", base_name, variant),
                span,
            })?
            .clone();
        if vdecl.fields.is_empty() {
            return Err(TypeError {
                message: format!(
                    "enum variant '{}.{}' takes no fields; write '{}.{}' without '()'",
                    base_name, variant, base_name, variant
                ),
                span,
            });
        }
        if args.len() != vdecl.fields.len() {
            return Err(TypeError {
                message: format!(
                    "enum variant '{}.{}' expects {} argument(s), got {}",
                    base_name,
                    variant,
                    vdecl.fields.len(),
                    args.len()
                ),
                span,
            });
        }

        let tp_set: HashSet<String> = template.type_params.iter().cloned().collect();
        let mut bindings = HashMap::new();
        if let Some(Type::Enum {
            module_idx: em,
            name: en,
        }) = expected
        {
            if let Some((om, ob, oa)) = self.mono.enum_origins.get(&(*em, en.clone())) {
                if *om == emod && ob == base_name {
                    for (tp, ty) in template.type_params.iter().zip(oa.iter()) {
                        bindings.insert(tp.clone(), ty.clone());
                    }
                }
            }
        }

        let mut checked_args = Vec::with_capacity(args.len());
        let mod_imports = self.mono.module_imports[emod].clone();
        for (arg, fdecl) in args.iter().zip(vdecl.fields.iter()) {
            let aty = self.check_expr(arg, None)?;
            unify_type_expr(
                &fdecl.ty,
                &aty,
                emod,
                &mod_imports,
                &tp_set,
                &mut bindings,
                &self.mono.struct_origins,
                &self.mono.enum_origins,
            );
            checked_args.push((arg, aty));
        }
        let mut resolved_args = Vec::with_capacity(template.type_params.len());
        for tp in &template.type_params {
            let ty = bindings.get(tp).cloned().ok_or_else(|| TypeError {
                message: format!(
                    "cannot infer type argument '{}' for '{}.{}'; write {}[...].{}(...)",
                    tp, base_name, variant, base_name, variant
                ),
                span,
            })?;
            resolved_args.push(ty);
        }
        let inst_name = self
            .mono
            .instantiate_enum(emod, base_name, resolved_args, span)?;
        let vinfo = self
            .mono
            .all_enums
            .get(&(emod, inst_name.clone()))
            .unwrap()
            .variants
            .iter()
            .find(|v| v.name == variant)
            .unwrap()
            .clone();
        for ((arg, got), (fname, fty)) in checked_args.into_iter().zip(vinfo.fields.iter()) {
            if !self.types_compatible(fty, &got, arg) {
                return Err(TypeError {
                    message: format!(
                        "argument '{}' to '{}.{}': expected '{}', found '{}'",
                        fname,
                        inst_name,
                        variant,
                        fty.display_name(),
                        got.display_name()
                    ),
                    span: arg.span,
                });
            }
            self.consume_if_owned_ident(arg, fty)?;
        }
        self.enum_variants.insert(
            (span.line, span.col),
            (emod, inst_name.clone(), variant.to_string()),
        );
        Ok(Type::Enum {
            module_idx: emod,
            name: inst_name,
        })
    }

    fn check_enum_unit_variant(
        &mut self,
        emod: usize,
        ename: &str,
        variant: &str,
        span: Span,
    ) -> Result<Type, TypeError> {
        let einfo = self.mono.all_enums.get(&(emod, ename.to_string())).unwrap();
        let vinfo = einfo
            .variants
            .iter()
            .find(|v| v.name == variant)
            .ok_or_else(|| TypeError {
                message: format!("enum '{}' has no variant '{}'", ename, variant),
                span,
            })?;
        if !vinfo.fields.is_empty() {
            return Err(TypeError {
                message: format!(
                    "enum variant '{}.{}' expects {} argument(s)",
                    ename,
                    variant,
                    vinfo.fields.len()
                ),
                span,
            });
        }
        self.enum_variants.insert(
            (span.line, span.col),
            (emod, ename.to_string(), variant.to_string()),
        );
        Ok(Type::Enum {
            module_idx: emod,
            name: ename.to_string(),
        })
    }

    fn check_enum_variant_call(
        &mut self,
        emod: usize,
        ename: &str,
        variant: &str,
        args: &[Expr],
        span: Span,
    ) -> Result<Type, TypeError> {
        let vinfo = {
            let einfo = self.mono.all_enums.get(&(emod, ename.to_string())).unwrap();
            einfo
                .variants
                .iter()
                .find(|v| v.name == variant)
                .ok_or_else(|| TypeError {
                    message: format!("enum '{}' has no variant '{}'", ename, variant),
                    span,
                })?
                .clone()
        };
        if vinfo.fields.is_empty() {
            return Err(TypeError {
                message: format!(
                    "enum variant '{}.{}' takes no fields; write '{}.{}' without '()'",
                    ename, variant, ename, variant
                ),
                span,
            });
        }
        if args.len() != vinfo.fields.len() {
            return Err(TypeError {
                message: format!(
                    "enum variant '{}.{}' expects {} argument(s), got {}",
                    ename,
                    variant,
                    vinfo.fields.len(),
                    args.len()
                ),
                span,
            });
        }
        for (arg, (fname, fty)) in args.iter().zip(vinfo.fields.iter()) {
            let got = self.check_expr(arg, Some(fty))?;
            if !self.types_compatible(fty, &got, arg) {
                return Err(TypeError {
                    message: format!(
                        "argument '{}' to '{}.{}': expected '{}', found '{}'",
                        fname,
                        ename,
                        variant,
                        fty.display_name(),
                        got.display_name()
                    ),
                    span: arg.span,
                });
            }
            self.consume_if_owned_ident(arg, fty)?;
        }
        self.enum_variants.insert(
            (span.line, span.col),
            (emod, ename.to_string(), variant.to_string()),
        );
        Ok(Type::Enum {
            module_idx: emod,
            name: ename.to_string(),
        })
    }

    fn check_map_key_expr(
        &mut self,
        key_expr: &Expr,
        expected_k: &Type,
        context: &str,
    ) -> Result<(), TypeError> {
        if *expected_k == Type::Str {
            if let ExprKind::Ident(name) = &key_expr.kind {
                if self.lookup_var(name).is_none() {
                    self.bare_map_keys
                        .insert((key_expr.span.line, key_expr.span.col), name.clone());
                    self.expr_types
                        .insert((key_expr.span.line, key_expr.span.col), Type::Str);
                    return Ok(());
                }
            }
        }
        let kt = self.check_expr(key_expr, Some(expected_k))?;
        if !self.types_compatible(expected_k, &kt, key_expr) {
            return Err(TypeError {
                message: format!(
                    "{}: expected '{}', found '{}'",
                    context,
                    expected_k.display_name(),
                    kt.display_name()
                ),
                span: key_expr.span,
            });
        }
        Ok(())
    }

    fn can_print_type(&self, ty: &Type) -> bool {
        if ty.is_numeric() || matches!(ty, Type::Bool | Type::Str) {
            return true;
        }
        match ty {
            Type::List(inner) | Type::Array(inner, _) => self.can_print_type(inner),
            Type::Map(k, v) => self.can_print_type(k) && self.can_print_type(v),
            Type::Struct { module_idx, name } => self
                .mono
                .all_structs
                .get(&(*module_idx, name.clone()))
                .map(|s| s.fields.iter().all(|(_, fty)| self.can_print_type(fty)))
                .unwrap_or(false),
            Type::Enum { module_idx, name } => self
                .mono
                .all_enums
                .get(&(*module_idx, name.clone()))
                .map(|e| {
                    e.variants
                        .iter()
                        .all(|v| v.fields.iter().all(|(_, fty)| self.can_print_type(fty)))
                })
                .unwrap_or(false),
            _ => false,
        }
    }

    fn can_compare_eq(&self, ty: &Type) -> bool {
        if ty.is_numeric() || matches!(ty, Type::Bool | Type::Str | Type::Ptr(_)) {
            return true;
        }
        if let Type::Enum { module_idx, name } = ty {
            if let Some(einfo) = self.mono.all_enums.get(&(*module_idx, name.clone())) {
                return einfo
                    .variants
                    .iter()
                    .all(|v| v.fields.iter().all(|(_, fty)| self.can_compare_eq(fty)));
            }
        }
        false
    }
}

enum EnumQualifier {
    Concrete(usize, String),
    Generic {
        mod_idx: usize,
        base_name: String,
        type_args: Vec<TypeExpr>,
    },
}

fn validate_map_types(key: &Type, val: &Type, span: Span) -> Result<(), TypeError> {
    if !(key.is_integer() || matches!(key, Type::Str | Type::Bool)) {
        return Err(TypeError {
            message: format!(
                "type '{}' cannot be used as a map key (use str, integer, or bool)",
                key.display_name()
            ),
            span,
        });
    }
    if matches!(val, Type::Void | Type::Arena | Type::Bytes | Type::Range) {
        return Err(TypeError {
            message: format!("type '{}' cannot be stored in a map", val.display_name()),
            span,
        });
    }
    Ok(())
}

fn validate_chan_elem(inner: &Type, span: Span) -> Result<(), TypeError> {
    if matches!(
        inner,
        Type::Void | Type::Range | Type::Arena | Type::Bytes | Type::Ptr(_)
    ) {
        return Err(TypeError {
            message: format!("Chan[T] cannot hold type '{}'", inner.display_name()),
            span,
        });
    }
    ensure_no_trait(inner, span)
}

fn ensure_no_trait(ty: &Type, span: Span) -> Result<(), TypeError> {
    match ty {
        Type::Trait { name, .. } => Err(TypeError {
            message: format!(
                "trait '{}' can only be used as a function parameter type",
                name
            ),
            span,
        }),
        Type::List(inner)
        | Type::Array(inner, _)
        | Type::Ptr(inner)
        | Type::Thread(inner)
        | Type::Future(inner)
        | Type::Chan(inner)
        | Type::Mutex(inner)
        | Type::RwLock(inner)
        | Type::Result(inner) => ensure_no_trait(inner, span),
        Type::Map(k, v) => {
            ensure_no_trait(k, span)?;
            ensure_no_trait(v, span)
        }
        _ => Ok(()),
    }
}

fn resolve_type_for_module(
    te: &TypeExpr,
    span: Span,
    module_idx: usize,
    imports: &HashMap<String, usize>,
    mono: &mut MonoState,
) -> Result<Type, TypeError> {
    match te {
        TypeExpr::Resolved(ty) => Ok(ty.clone()),
        TypeExpr::Named(n) => match n.as_str() {
            "int" => Ok(Type::Int),
            "i8" => Ok(Type::I8),
            "i16" => Ok(Type::I16),
            "i32" => Ok(Type::I32),
            "u8" => Ok(Type::U8),
            "u16" => Ok(Type::U16),
            "u32" => Ok(Type::U32),
            "u64" => Ok(Type::U64),
            "f32" => Ok(Type::F32),
            "f64" => Ok(Type::F64),
            "bool" => Ok(Type::Bool),
            "str" => Ok(Type::Str),
            "bytes" => Ok(Type::Bytes),
            other => {
                if mono.all_structs.contains_key(&(module_idx, other.to_string())) {
                    Ok(Type::Struct {
                        module_idx,
                        name: other.to_string(),
                    })
                } else if mono.all_enums.contains_key(&(module_idx, other.to_string())) {
                    Ok(Type::Enum {
                        module_idx,
                        name: other.to_string(),
                    })
                } else if mono.all_traits.contains_key(&(module_idx, other.to_string())) {
                    Ok(Type::Trait {
                        module_idx,
                        name: other.to_string(),
                    })
                } else if mono.generic_structs.contains_key(&(module_idx, other.to_string()))
                    || mono.generic_enums.contains_key(&(module_idx, other.to_string()))
                {
                    Err(TypeError {
                        message: format!(
                            "generic type '{}' requires type arguments, e.g. {}[...]",
                            other, other
                        ),
                        span,
                    })
                } else {
                    Err(TypeError {
                        message: format!("unknown type '{}'", other),
                        span,
                    })
                }
            }
        },
        TypeExpr::Qualified { module, name } => {
            let &target_idx = imports.get(module).ok_or_else(|| TypeError {
                message: format!("unknown module '{}'", module),
                span,
            })?;
            if mono.all_structs.contains_key(&(target_idx, name.clone())) {
                Ok(Type::Struct {
                    module_idx: target_idx,
                    name: name.clone(),
                })
            } else if mono.all_enums.contains_key(&(target_idx, name.clone())) {
                Ok(Type::Enum {
                    module_idx: target_idx,
                    name: name.clone(),
                })
            } else if mono.all_traits.contains_key(&(target_idx, name.clone())) {
                Ok(Type::Trait {
                    module_idx: target_idx,
                    name: name.clone(),
                })
            } else if mono.generic_structs.contains_key(&(target_idx, name.clone()))
                || mono.generic_enums.contains_key(&(target_idx, name.clone()))
            {
                Err(TypeError {
                    message: format!(
                        "generic type '{}.{}' requires type arguments, e.g. {}.{}[...]",
                        module, name, module, name
                    ),
                    span,
                })
            } else {
                Err(TypeError {
                    message: format!("module '{}' has no type '{}'", module, name),
                    span,
                })
            }
        }
        TypeExpr::Generic { module, name, args } => {
            let target_idx = if let Some(alias) = module {
                *imports.get(alias).ok_or_else(|| TypeError {
                    message: format!("unknown module '{}'", alias),
                    span,
                })?
            } else {
                module_idx
            };
            let mut resolved_args = Vec::with_capacity(args.len());
            for a in args {
                resolved_args.push(resolve_type_for_module(a, span, module_idx, imports, mono)?);
            }
            if mono.generic_structs.contains_key(&(target_idx, name.clone())) {
                let inst_name = mono.instantiate_struct(target_idx, name, resolved_args, span)?;
                Ok(Type::Struct {
                    module_idx: target_idx,
                    name: inst_name,
                })
            } else if mono.generic_enums.contains_key(&(target_idx, name.clone())) {
                let inst_name = mono.instantiate_enum(target_idx, name, resolved_args, span)?;
                Ok(Type::Enum {
                    module_idx: target_idx,
                    name: inst_name,
                })
            } else if mono.all_structs.contains_key(&(target_idx, name.clone()))
                || mono.all_enums.contains_key(&(target_idx, name.clone()))
                || mono.all_traits.contains_key(&(target_idx, name.clone()))
            {
                Err(TypeError {
                    message: format!("type '{}' does not take generic type arguments", name),
                    span,
                })
            } else {
                Err(TypeError {
                    message: format!("unknown generic type '{}'", name),
                    span,
                })
            }
        }
        TypeExpr::List(inner) => Ok(Type::List(Box::new(resolve_type_for_module(
            inner, span, module_idx, imports, mono,
        )?))),
        TypeExpr::Array(inner, len) => Ok(Type::Array(
            Box::new(resolve_type_for_module(
                inner, span, module_idx, imports, mono,
            )?),
            *len,
        )),
        TypeExpr::Map(k, v) => {
            let kt = resolve_type_for_module(k, span, module_idx, imports, mono)?;
            let vt = resolve_type_for_module(v, span, module_idx, imports, mono)?;
            validate_map_types(&kt, &vt, span)?;
            Ok(Type::Map(Box::new(kt), Box::new(vt)))
        }
        TypeExpr::Ptr(inner) => {
            let it = resolve_type_for_module(inner, span, module_idx, imports, mono)?;
            if it.is_owned(&mono.all_structs, &mono.all_enums)
                || matches!(it, Type::Arena | Type::Bytes | Type::Void | Type::Range)
            {
                return Err(TypeError {
                    message: format!(
                        "raw ptr[T] cannot point to managed or special type '{}'",
                        it.display_name()
                    ),
                    span,
                });
            }
            Ok(Type::Ptr(Box::new(it)))
        }
        TypeExpr::Thread(inner) => {
            let it = match inner.as_ref() {
                TypeExpr::Named(n) if n == "void" => Type::Void,
                _ => resolve_type_for_module(inner, span, module_idx, imports, mono)?,
            };
            Ok(Type::Thread(Box::new(it)))
        }
        TypeExpr::Future(inner) => {
            let it = match inner.as_ref() {
                TypeExpr::Named(n) if n == "void" => Type::Void,
                _ => resolve_type_for_module(inner, span, module_idx, imports, mono)?,
            };
            Ok(Type::Future(Box::new(it)))
        }
        TypeExpr::Chan(inner) => {
            let it = resolve_type_for_module(inner, span, module_idx, imports, mono)?;
            validate_chan_elem(&it, span)?;
            Ok(Type::Chan(Box::new(it)))
        }
        TypeExpr::Mutex(inner) => {
            let it = resolve_type_for_module(inner, span, module_idx, imports, mono)?;
            validate_chan_elem(&it, span)?;
            Ok(Type::Mutex(Box::new(it)))
        }
        TypeExpr::RwLock(inner) => {
            let it = resolve_type_for_module(inner, span, module_idx, imports, mono)?;
            validate_chan_elem(&it, span)?;
            Ok(Type::RwLock(Box::new(it)))
        }
        TypeExpr::Result(inner) => Ok(Type::Result(Box::new(resolve_type_for_module(
            inner, span, module_idx, imports, mono,
        )?))),
        TypeExpr::Fn { params, ret } => {
            let mut rparams = Vec::with_capacity(params.len());
            for p in params {
                let pt = resolve_type_for_module(p, span, module_idx, imports, mono)?;
                ensure_no_trait(&pt, span)?;
                rparams.push(pt);
            }
            let rret = match ret {
                Some(r) => {
                    let rt = resolve_type_for_module(r, span, module_idx, imports, mono)?;
                    ensure_no_trait(&rt, span)?;
                    rt
                }
                None => Type::Void,
            };
            Ok(Type::Fn {
                params: rparams,
                ret: Box::new(rret),
            })
        }
    }
}

fn stmt_span(s: &Stmt) -> Span {
    match s {
        Stmt::Let { span, .. }
        | Stmt::Set { span, .. }
        | Stmt::Write { span, .. }
        | Stmt::If { span, .. }
        | Stmt::Match { span, .. }
        | Stmt::RepeatWhile { span, .. }
        | Stmt::RepeatIn { span, .. }
        | Stmt::Return { span, .. }
        | Stmt::Break { span }
        | Stmt::Continue { span }
        | Stmt::Arena { span, .. }
        | Stmt::Assert { span, .. }
        | Stmt::Unsafe { span, .. }
        | Stmt::Expr { span, .. } => *span,
    }
}

fn compute_iface_hash(
    module_idx: usize,
    all_structs: &HashMap<(usize, String), StructInfo>,
    all_enums: &HashMap<(usize, String), EnumInfo>,
    all_traits: &HashMap<(usize, String), TraitInfo>,
    local_fns: &HashMap<String, FnSig>,
) -> u64 {
    let mut parts = BTreeMap::<String, String>::new();
    for ((m, sname), sinfo) in all_structs {
        if *m == module_idx {
            let fstr: Vec<String> = sinfo
                .fields
                .iter()
                .map(|(fnm, fty)| format!("{}:{:?}", fnm, fty))
                .collect();
            let tstr: Vec<String> = sinfo
                .traits
                .iter()
                .map(|(tm, tn)| format!("{}:{}", tm, tn))
                .collect();
            let mstr: Vec<String> = sinfo
                .methods
                .iter()
                .map(|ms| format!("{}:{:?}:{:?}->{:?}", ms.name, ms.self_mode, ms.params, ms.return_type))
                .collect();
            parts.insert(
                format!("S:{}", sname),
                format!("{}|w=[{}]|m=[{}]", fstr.join(","), tstr.join(","), mstr.join(";")),
            );
        }
    }
    for ((m, tname), tinfo) in all_traits {
        if *m == module_idx {
            let mstr: Vec<String> = tinfo
                .methods
                .iter()
                .map(|ms| format!("{}:{:?}:{:?}->{:?}", ms.name, ms.self_mode, ms.params, ms.return_type))
                .collect();
            parts.insert(format!("T:{}", tname), mstr.join(";"));
        }
    }
    for ((m, ename), einfo) in all_enums {
        if *m == module_idx {
            let vstr: Vec<String> = einfo
                .variants
                .iter()
                .map(|v| {
                    let fstr: Vec<String> = v
                        .fields
                        .iter()
                        .map(|(fnm, fty)| format!("{}:{:?}", fnm, fty))
                        .collect();
                    format!("{}({})", v.name, fstr.join(","))
                })
                .collect();
            parts.insert(format!("E:{}", ename), vstr.join("|"));
        }
    }
    for (fname, sig) in local_fns {
        let pstr: Vec<String> = sig
            .params
            .iter()
            .map(|(pn, pm, pt)| format!("{}:{:?}:{:?}", pn, pm, pt))
            .collect();
        parts.insert(
            format!("F:{}", fname),
            format!("({})->{:?}:{}", pstr.join(","), sig.return_type, sig.is_extern),
        );
    }
    let mut buf = String::new();
    for (k, v) in parts {
        buf.push_str(&k);
        buf.push('=');
        buf.push_str(&v);
        buf.push(';');
    }
    fnv1a_64(buf.as_bytes())
}
