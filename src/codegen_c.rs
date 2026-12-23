use std::collections::{BTreeSet, HashMap, HashSet};
use std::fmt::Write;

use crate::ast::*;
use crate::checker::{CheckedModule, CheckedProject};
use crate::types::{FnSig, MethodSig, Type};

#[derive(Clone, Default)]
pub struct CodegenOptions {
    pub release_unsafe: bool,
    pub test_mode: bool,
    pub test_filter: Option<String>,
}

pub struct CodegenC<'a> {
    programs: &'a [&'a Program],
    checked: &'a CheckedProject,
    module_idx: usize,
    active_src_module: usize,
    opts: CodegenOptions,
    out: String,
    decls: String,
    spec_protos: String,
    tmp_counter: usize,
    indent: usize,
    scopes: Vec<ScopeFrame>,
    loop_stack: Vec<(usize, Option<String>)>,
    var_types: HashMap<String, Type>,
    mut_params: HashSet<String>,
    trait_param_map: HashMap<String, Type>,
    current_ret_ty: Option<Type>,
    pending_specs: Vec<(usize, String, Vec<Type>)>,
    emitted_specs: HashMap<(usize, String, String), String>,
    list_types: BTreeSet<String>,
    list_type_map: HashMap<String, Type>,
    array_types: BTreeSet<String>,
    array_type_map: HashMap<String, (Type, usize)>,
    map_types: BTreeSet<String>,
    map_type_map: HashMap<String, (Type, Type)>,
    result_types: BTreeSet<String>,
    result_type_map: HashMap<String, Type>,
    thread_types: BTreeSet<String>,
    thread_type_map: HashMap<String, Type>,
    future_types: BTreeSet<String>,
    future_type_map: HashMap<String, Type>,
    chan_types: BTreeSet<String>,
    chan_type_map: HashMap<String, Type>,
    mutex_types: BTreeSet<String>,
    mutex_type_map: HashMap<String, Type>,
    rwlock_types: BTreeSet<String>,
    rwlock_type_map: HashMap<String, Type>,
    spawn_counter: usize,
    fn_types: BTreeSet<String>,
    fn_type_map: HashMap<String, (Vec<Type>, Type)>,
    closure_counter: usize,
    fn_wrap_emitted: HashMap<(usize, String), String>,
}

#[derive(Default, Clone)]
struct ScopeFrame {
    owned_vars: Vec<(String, Type)>,
    arenas: Vec<String>,
}

impl<'a> CodegenC<'a> {
    pub fn generate(
        program: &Program,
        checked: &CheckedProject,
        opts: CodegenOptions,
    ) -> String {
        let progs = [program];
        CodegenC::generate_module(&progs, checked, 0, opts)
    }

    pub fn generate_module(
        programs: &'a [&'a Program],
        checked: &'a CheckedProject,
        module_idx: usize,
        opts: CodegenOptions,
    ) -> String {
        let mut cg = Self {
            programs,
            checked,
            module_idx,
            active_src_module: module_idx,
            opts,
            out: String::new(),
            decls: String::new(),
            spec_protos: String::new(),
            tmp_counter: 0,
            indent: 0,
            scopes: Vec::new(),
            loop_stack: Vec::new(),
            var_types: HashMap::new(),
            mut_params: HashSet::new(),
            trait_param_map: HashMap::new(),
            current_ret_ty: None,
            pending_specs: Vec::new(),
            emitted_specs: HashMap::new(),
            list_types: BTreeSet::new(),
            list_type_map: HashMap::new(),
            array_types: BTreeSet::new(),
            array_type_map: HashMap::new(),
            map_types: BTreeSet::new(),
            map_type_map: HashMap::new(),
            result_types: BTreeSet::new(),
            result_type_map: HashMap::new(),
            thread_types: BTreeSet::new(),
            thread_type_map: HashMap::new(),
            future_types: BTreeSet::new(),
            future_type_map: HashMap::new(),
            chan_types: BTreeSet::new(),
            chan_type_map: HashMap::new(),
            mutex_types: BTreeSet::new(),
            mutex_type_map: HashMap::new(),
            rwlock_types: BTreeSet::new(),
            rwlock_type_map: HashMap::new(),
            spawn_counter: 0,
            fn_types: BTreeSet::new(),
            fn_type_map: HashMap::new(),
            closure_counter: 0,
            fn_wrap_emitted: HashMap::new(),
        };
        cg.emit_program();
        cg.finish()
    }

    fn current_module(&self) -> &CheckedModule {
        &self.checked.modules[self.module_idx]
    }

    fn current_src_module(&self) -> &CheckedModule {
        &self.checked.modules[self.active_src_module]
    }

    fn struct_c_name(&self, module_idx: usize, name: &str) -> String {
        format!("{}st_{}", self.checked.all_module_prefixes[module_idx], name)
    }

    fn struct_method_c_name(&self, module_idx: usize, struct_name: &str, method: &str) -> String {
        format!("{}_m_{}", self.struct_c_name(module_idx, struct_name), method)
    }

    fn enum_c_name(&self, module_idx: usize, name: &str) -> String {
        format!("{}en_{}", self.checked.all_module_prefixes[module_idx], name)
    }

    fn fn_c_name(&self, module_idx: usize, name: &str) -> String {
        if !self.opts.test_mode && module_idx == self.checked.entry_idx && name == "main" {
            "main".to_string()
        } else {
            format!("{}fn_{}", self.checked.all_module_prefixes[module_idx], name)
        }
    }

    fn mangle(&self, ty: &Type) -> String {
        Self::mangle_type(ty, &self.checked.all_module_prefixes)
    }

    fn fresh_tmp(&mut self, prefix: &str) -> String {
        self.tmp_counter += 1;
        format!("__el_{}_{}", prefix, self.tmp_counter)
    }

    fn mangle_type(ty: &Type, prefixes: &[String]) -> String {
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
            Type::List(inner) => format!("list_{}", Self::mangle_type(inner, prefixes)),
            Type::Array(inner, len) => {
                format!("arr_{}_{}", len, Self::mangle_type(inner, prefixes))
            }
            Type::Map(k, v) => {
                format!(
                    "map_{}_{}",
                    Self::mangle_type(k, prefixes),
                    Self::mangle_type(v, prefixes)
                )
            }
            Type::Ptr(inner) => format!("ptr_{}", Self::mangle_type(inner, prefixes)),
            Type::Thread(inner) => format!("thr_{}", Self::mangle_type(inner, prefixes)),
            Type::Future(inner) => format!("fut_{}", Self::mangle_type(inner, prefixes)),
            Type::Chan(inner) => format!("ch_{}", Self::mangle_type(inner, prefixes)),
            Type::Mutex(inner) => format!("mtx_{}", Self::mangle_type(inner, prefixes)),
            Type::RwLock(inner) => format!("rw_{}", Self::mangle_type(inner, prefixes)),
            Type::Result(inner) => format!("res_{}", Self::mangle_type(inner, prefixes)),
            Type::Struct { module_idx, name } => format!("{}st_{}", prefixes[*module_idx], name),
            Type::Enum { module_idx, name } => format!("{}en_{}", prefixes[*module_idx], name),
            Type::Fn { params, ret } => {
                let mut s = format!("fn_{}", params.len());
                for p in params {
                    s.push('_');
                    s.push_str(&Self::mangle_type(p, prefixes));
                }
                s.push_str("_r_");
                s.push_str(&Self::mangle_type(ret, prefixes));
                s
            }
            _ => "void".into(),
        }
    }

    fn c_type(&mut self, ty: &Type) -> String {
        match ty {
            Type::Int => "int64_t".into(),
            Type::I8 => "int8_t".into(),
            Type::I16 => "int16_t".into(),
            Type::I32 => "int32_t".into(),
            Type::U8 => "uint8_t".into(),
            Type::U16 => "uint16_t".into(),
            Type::U32 => "uint32_t".into(),
            Type::U64 => "uint64_t".into(),
            Type::F32 => "float".into(),
            Type::F64 => "double".into(),
            Type::Bool => "bool".into(),
            Type::Str => "el_str".into(),
            Type::Bytes => "el_bytes".into(),
            Type::Arena => "el_arena*".into(),
            Type::Void => "void".into(),
            Type::Struct { module_idx, name } => self.struct_c_name(*module_idx, name),
            Type::Enum { module_idx, name } => self.enum_c_name(*module_idx, name),
            Type::List(inner) => {
                let name = format!("el_list_{}", self.mangle(inner));
                self.register_list_type(inner);
                name
            }
            Type::Array(inner, len) => {
                let name = format!("el_arr_{}_{}", len, self.mangle(inner));
                self.register_array_type(inner, *len);
                name
            }
            Type::Map(k, v) => {
                let name = format!("el_map_{}_{}", self.mangle(k), self.mangle(v));
                self.register_map_type(k, v);
                name
            }
            Type::Ptr(inner) => {
                let ct = self.c_type(inner);
                format!("{}*", ct)
            }
            Type::Thread(inner) => {
                let name = format!("el_thread_{}", self.mangle(inner));
                self.register_thread_type(inner);
                name
            }
            Type::Future(inner) => {
                let name = format!("el_future_{}", self.mangle(inner));
                self.register_future_type(inner);
                name
            }
            Type::Chan(inner) => {
                let name = format!("el_chan_{}", self.mangle(inner));
                self.register_chan_type(inner);
                name
            }
            Type::Mutex(inner) => {
                let name = format!("el_mutex_{}", self.mangle(inner));
                self.register_mutex_type(inner);
                name
            }
            Type::RwLock(inner) => {
                let name = format!("el_rwlock_{}", self.mangle(inner));
                self.register_rwlock_type(inner);
                name
            }
            Type::Result(inner) => {
                let name = format!("el_res_{}", self.mangle(inner));
                self.register_result_type(inner);
                name
            }
            Type::Fn { params, ret } => {
                let key = self.mangle(ty);
                self.register_fn_type(params, ret);
                format!("el_fn_{}", key)
            }
            Type::Range | Type::Trait { .. } => "void".into(),
        }
    }

    fn register_list_type(&mut self, inner: &Type) {
        self.collect_type(inner);
        let key = self.mangle(inner);
        if self.list_types.insert(key.clone()) {
            self.list_type_map.insert(key, inner.clone());
        }
    }

    fn register_array_type(&mut self, inner: &Type, len: usize) {
        self.collect_type(inner);
        let key = format!("{}_{}", len, self.mangle(inner));
        if self.array_types.insert(key.clone()) {
            self.array_type_map.insert(key, (inner.clone(), len));
        }
    }

    fn register_map_type(&mut self, k: &Type, v: &Type) {
        self.collect_type(k);
        self.collect_type(v);
        self.register_list_type(k);
        self.register_list_type(v);
        self.register_result_type(v);
        let key = format!("{}_{}", self.mangle(k), self.mangle(v));
        if self.map_types.insert(key.clone()) {
            self.map_type_map.insert(key, (k.clone(), v.clone()));
        }
    }

    fn register_result_type(&mut self, inner: &Type) {
        self.collect_type(inner);
        let key = self.mangle(inner);
        if self.result_types.insert(key.clone()) {
            self.result_type_map.insert(key, inner.clone());
        }
    }

    fn register_thread_type(&mut self, inner: &Type) {
        if *inner != Type::Void {
            self.collect_type(inner);
        }
        let key = self.mangle(inner);
        if self.thread_types.insert(key.clone()) {
            self.thread_type_map.insert(key, inner.clone());
        }
    }

    fn register_future_type(&mut self, inner: &Type) {
        if *inner != Type::Void {
            self.collect_type(inner);
        }
        let key = self.mangle(inner);
        if self.future_types.insert(key.clone()) {
            self.future_type_map.insert(key, inner.clone());
        }
    }

    fn register_chan_type(&mut self, inner: &Type) {
        self.collect_type(inner);
        self.register_result_type(inner);
        let key = self.mangle(inner);
        if self.chan_types.insert(key.clone()) {
            self.chan_type_map.insert(key, inner.clone());
        }
    }

    fn register_mutex_type(&mut self, inner: &Type) {
        self.collect_type(inner);
        let key = self.mangle(inner);
        if self.mutex_types.insert(key.clone()) {
            self.mutex_type_map.insert(key, inner.clone());
        }
    }

    fn register_rwlock_type(&mut self, inner: &Type) {
        self.collect_type(inner);
        let key = self.mangle(inner);
        if self.rwlock_types.insert(key.clone()) {
            self.rwlock_type_map.insert(key, inner.clone());
        }
    }

    fn register_fn_type(&mut self, params: &[Type], ret: &Type) {
        for p in params {
            self.collect_type(p);
        }
        if *ret != Type::Void {
            self.collect_type(ret);
        }
        let fty = Type::Fn {
            params: params.to_vec(),
            ret: Box::new(ret.clone()),
        };
        let key = self.mangle(&fty);
        if self.fn_types.insert(key.clone()) {
            self.fn_type_map
                .insert(key, (params.to_vec(), ret.clone()));
        }
    }

    fn collect_type(&mut self, ty: &Type) {
        match ty {
            Type::List(inner) => self.register_list_type(inner),
            Type::Array(inner, len) => self.register_array_type(inner, *len),
            Type::Map(k, v) => self.register_map_type(k, v),
            Type::Ptr(inner) => self.collect_type(inner),
            Type::Thread(inner) => self.register_thread_type(inner),
            Type::Future(inner) => self.register_future_type(inner),
            Type::Chan(inner) => self.register_chan_type(inner),
            Type::Mutex(inner) => self.register_mutex_type(inner),
            Type::RwLock(inner) => self.register_rwlock_type(inner),
            Type::Result(inner) => self.register_result_type(inner),
            Type::Fn { params, ret } => self.register_fn_type(params, ret),
            _ => {}
        }
    }

    fn collect_all_types(&mut self) {
        let cur_exprs: Vec<Type> = self.current_module().expr_types.values().cloned().collect();
        for ty in cur_exprs {
            self.collect_type(&ty);
        }
        let cur_vars: Vec<Type> = self.current_module().var_types.values().cloned().collect();
        for ty in cur_vars {
            self.collect_type(&ty);
        }
        let cur_closures: Vec<crate::checker::ClosureMeta> =
            self.current_module().closures.values().cloned().collect();
        for cm in cur_closures {
            for (_, t) in &cm.captures {
                self.collect_type(t);
            }
            for (_, _, t) in &cm.params {
                self.collect_type(t);
            }
            self.collect_type(&cm.ret);
        }
        for m_idx in 0..=self.module_idx {
            let fns: Vec<FnSig> = self.checked.modules[m_idx]
                .functions
                .values()
                .cloned()
                .collect();
            let has_generic = fns.iter().any(sig_is_generic);
            for sig in fns {
                for (_, _, ty) in &sig.params {
                    self.collect_type(ty);
                }
                self.collect_type(&sig.return_type);
            }
            if has_generic && m_idx != self.module_idx {
                let dep_exprs: Vec<Type> =
                    self.checked.modules[m_idx].expr_types.values().cloned().collect();
                for ty in dep_exprs {
                    self.collect_type(&ty);
                }
                let dep_vars: Vec<Type> =
                    self.checked.modules[m_idx].var_types.values().cloned().collect();
                for ty in dep_vars {
                    self.collect_type(&ty);
                }
                let dep_closures: Vec<crate::checker::ClosureMeta> =
                    self.checked.modules[m_idx].closures.values().cloned().collect();
                for cm in dep_closures {
                    for (_, t) in &cm.captures {
                        self.collect_type(t);
                    }
                    for (_, _, t) in &cm.params {
                        self.collect_type(t);
                    }
                    self.collect_type(&cm.ret);
                }
            }
        }
        let struct_tys: Vec<Type> = self
            .checked
            .all_structs
            .values()
            .flat_map(|s| {
                s.fields
                    .iter()
                    .map(|(_, t)| t.clone())
                    .chain(s.methods.iter().flat_map(|ms| {
                        ms.params
                            .iter()
                            .map(|(_, _, t)| t.clone())
                            .chain(std::iter::once(ms.return_type.clone()))
                    }))
            })
            .collect();
        for ty in struct_tys {
            self.collect_type(&ty);
        }
        let enum_field_tys: Vec<Type> = self
            .checked
            .all_enums
            .values()
            .flat_map(|e| {
                e.variants
                    .iter()
                    .flat_map(|v| v.fields.iter().map(|(_, t)| t.clone()))
            })
            .collect();
        for ty in enum_field_tys {
            self.collect_type(&ty);
        }
        self.register_result_type(&Type::Int);
        self.register_result_type(&Type::Str);
        self.register_result_type(&Type::Bool);
    }

    fn write_indent(&mut self) {
        for _ in 0..self.indent {
            self.out.push_str("    ");
        }
    }

    fn emit_line(&mut self, line: &str) {
        self.write_indent();
        self.out.push_str(line);
        self.out.push('\n');
    }

    fn push_scope(&mut self) {
        self.scopes.push(ScopeFrame::default());
    }

    fn pop_scope_and_cleanup(&mut self) {
        if let Some(frame) = self.scopes.pop() {
            self.emit_frame_cleanup(&frame);
        }
    }

    fn emit_all_scopes_cleanup(&mut self) {
        let frames: Vec<_> = self.scopes.iter().rev().cloned().collect();
        for frame in frames {
            self.emit_frame_cleanup(&frame);
        }
    }

    fn emit_frame_cleanup(&mut self, frame: &ScopeFrame) {
        for (name, ty) in frame.owned_vars.iter().rev() {
            self.emit_free_var(name, ty);
        }
        for arena in frame.arenas.iter().rev() {
            self.emit_line(&format!("el_arena_free({});", arena));
        }
    }

    fn is_ty_owned(&self, ty: &Type) -> bool {
        ty.is_owned(&self.checked.all_structs, &self.checked.all_enums)
    }

    fn emit_free_var(&mut self, expr_c: &str, ty: &Type) {
        let stmt = self.format_free_stmt(expr_c, ty);
        if !stmt.is_empty() {
            self.emit_line(&stmt);
        }
    }

    fn format_not_eq_return_false(
        &self,
        lhs: &str,
        rhs: &str,
        ty: &Type,
        indent: &str,
    ) -> String {
        match ty {
            Type::Str => format!("{}if (!el_str_eq({}, {})) return false;", indent, lhs, rhs),
            Type::Struct { module_idx, name } => {
                let cname = self.struct_c_name(*module_idx, name);
                format!("{}if (!el_struct_{}_eq({}, {})) return false;", indent, cname, lhs, rhs)
            }
            Type::Enum { module_idx, name } => {
                let cname = self.enum_c_name(*module_idx, name);
                format!("{}if (!el_enum_{}_eq({}, {})) return false;", indent, cname, lhs, rhs)
            }
            Type::List(inner) => {
                let inner_neq = self.format_not_eq_return_false(
                    &format!("({}).data[_eq_i]", lhs),
                    &format!("({}).data[_eq_i]", rhs),
                    inner,
                    &format!("{}    ", indent),
                );
                format!(
                    "{ind}if (({l}).len != ({r}).len) return false;\n{ind}for (int64_t _eq_i = 0; _eq_i < ({l}).len; _eq_i++) {{\n{inner}\n{ind}}}",
                    ind = indent,
                    l = lhs,
                    r = rhs,
                    inner = inner_neq
                )
            }
            Type::Array(inner, len) => {
                let inner_neq = self.format_not_eq_return_false(
                    &format!("({}).data[_eq_i]", lhs),
                    &format!("({}).data[_eq_i]", rhs),
                    inner,
                    &format!("{}    ", indent),
                );
                format!(
                    "{ind}for (int64_t _eq_i = 0; _eq_i < (int64_t){len}; _eq_i++) {{\n{inner}\n{ind}}}",
                    ind = indent,
                    len = len,
                    inner = inner_neq
                )
            }
            Type::Result(inner) => {
                let val_neq = self.format_not_eq_return_false(
                    &format!("({}).value", lhs),
                    &format!("({}).value", rhs),
                    inner,
                    &format!("{}    ", indent),
                );
                format!(
                    "{ind}if (({l}).ok != ({r}).ok) return false;\n{ind}if (({l}).ok) {{\n{val}\n{ind}}} else if (!el_str_eq(({l}).err, ({r}).err)) return false;",
                    ind = indent,
                    l = lhs,
                    r = rhs,
                    val = val_neq
                )
            }
            Type::Fn { .. } => {
                format!(
                    "{}if (({}).fn != ({}).fn || ({}).env != ({}).env) return false;",
                    indent, lhs, rhs, lhs, rhs
                )
            }
            Type::Chan(_) | Type::Mutex(_) | Type::RwLock(_) => {
                format!("{}if (({}).ptr != ({}).ptr) return false;", indent, lhs, rhs)
            }
            Type::Map(_, _) | Type::Thread(_) | Type::Bytes | Type::Arena | Type::Void | Type::Range => {
                format!("{}(void)({}); (void)({});", indent, lhs, rhs)
            }
            _ => format!("{}if (({}) != ({})) return false;", indent, lhs, rhs),
        }
    }

    fn format_free_stmt(&self, target_expr_c: &str, ty: &Type) -> String {
        if !self.is_ty_owned(ty) {
            return String::new();
        }
        match ty {
            Type::Str => format!("el_str_free(&({}));", target_expr_c),
            Type::List(inner) => format!("el_list_{}_free(&({}));", self.mangle(inner), target_expr_c),
            Type::Array(inner, len) => {
                format!("el_arr_{}_{}_free(&({}));", len, self.mangle(inner), target_expr_c)
            }
            Type::Map(k, v) => format!(
                "el_map_{}_{}_free(&({}));",
                self.mangle(k),
                self.mangle(v),
                target_expr_c
            ),
            Type::Thread(inner) => format!(
                "el_thread_{}_free(&({}));",
                self.mangle(inner),
                target_expr_c
            ),
            Type::Future(inner) => format!(
                "el_future_{}_free(&({}));",
                self.mangle(inner),
                target_expr_c
            ),
            Type::Chan(inner) => format!(
                "el_chan_{}_free(&({}));",
                self.mangle(inner),
                target_expr_c
            ),
            Type::Mutex(inner) => format!(
                "el_mutex_{}_free(&({}));",
                self.mangle(inner),
                target_expr_c
            ),
            Type::RwLock(inner) => format!(
                "el_rwlock_{}_free(&({}));",
                self.mangle(inner),
                target_expr_c
            ),
            Type::Result(inner) => {
                format!("el_res_{}_free(&({}));", self.mangle(inner), target_expr_c)
            }
            Type::Struct { module_idx, name } => {
                let cname = self.struct_c_name(*module_idx, name);
                format!("el_struct_{}_free(&({}));", cname, target_expr_c)
            }
            Type::Enum { module_idx, name } => {
                let cname = self.enum_c_name(*module_idx, name);
                format!("el_enum_{}_free(&({}));", cname, target_expr_c)
            }
            Type::Fn { .. } => {
                format!("el_fn_{}_free(&({}));", self.mangle(ty), target_expr_c)
            }
            _ => String::new(),
        }
    }

    fn format_clone_expr(&self, val_c: &str, ty: &Type) -> String {
        if !self.is_ty_owned(ty) {
            return val_c.to_string();
        }
        format!("el_clone_{}({})", self.mangle(ty), val_c)
    }

    fn emit_composite_layout(&mut self, ty: &Type, emitted: &mut HashSet<String>) {
        match ty {
            Type::Struct { module_idx, name } => {
                let cname = self.struct_c_name(*module_idx, name);
                let tag = format!("S:{}", cname);
                if !emitted.insert(tag) {
                    return;
                }
                let sinfo = self
                    .checked
                    .all_structs
                    .get(&(*module_idx, name.clone()))
                    .unwrap()
                    .clone();
                for (_, fty) in &sinfo.fields {
                    self.emit_composite_layout(fty, emitted);
                }
                writeln!(self.decls, "struct {} {{", cname).unwrap();
                for (fname, fty) in &sinfo.fields {
                    let ct = self.c_type(fty);
                    writeln!(self.decls, "    {} {};", ct, fname).unwrap();
                }
                writeln!(self.decls, "}};").unwrap();
            }
            Type::Enum { module_idx, name } => {
                let cname = self.enum_c_name(*module_idx, name);
                let tag = format!("E:{}", cname);
                if !emitted.insert(tag) {
                    return;
                }
                let einfo = self
                    .checked
                    .all_enums
                    .get(&(*module_idx, name.clone()))
                    .unwrap()
                    .clone();
                for v in &einfo.variants {
                    for (_, fty) in &v.fields {
                        self.emit_composite_layout(fty, emitted);
                    }
                }
                writeln!(self.decls, "struct {} {{", cname).unwrap();
                writeln!(self.decls, "    {}_tag tag;", cname).unwrap();
                let has_data = einfo.variants.iter().any(|v| !v.fields.is_empty());
                if has_data {
                    writeln!(self.decls, "    union {{").unwrap();
                    for v in &einfo.variants {
                        if !v.fields.is_empty() {
                            writeln!(self.decls, "        struct {{").unwrap();
                            for (fname, fty) in &v.fields {
                                let ct = self.c_type(fty);
                                writeln!(self.decls, "            {} {};", ct, fname).unwrap();
                            }
                            writeln!(self.decls, "        }} {};", v.name).unwrap();
                        }
                    }
                    writeln!(self.decls, "    }} data;").unwrap();
                }
                writeln!(self.decls, "}};").unwrap();
            }
            Type::Array(inner, len) => {
                let key = format!("{}_{}", len, self.mangle(inner));
                let tag = format!("A:{}", key);
                if !emitted.insert(tag) {
                    return;
                }
                self.emit_composite_layout(inner, emitted);
                let elem_c = self.c_type(inner);
                writeln!(
                    self.decls,
                    "typedef struct {{ {} data[{}]; }} el_arr_{};",
                    elem_c, len, key
                )
                .unwrap();
            }
            Type::Result(inner) => {
                let key = self.mangle(inner);
                let tag = format!("R:{}", key);
                if !emitted.insert(tag) {
                    return;
                }
                self.emit_composite_layout(inner, emitted);
                let val_c = self.c_type(inner);
                writeln!(
                    self.decls,
                    "typedef struct {{ bool ok; {} value; el_str err; }} el_res_{};",
                    val_c, key
                )
                .unwrap();
            }
            Type::Fn { params, ret } => {
                let key = self.mangle(ty);
                let tag = format!("F:{}", key);
                if !emitted.insert(tag) {
                    return;
                }
                self.emit_composite_layout(ret, emitted);
                for p in params {
                    self.emit_composite_layout(p, emitted);
                }
                let ret_c = self.c_type(ret);
                let mut fp_params = vec!["void*".to_string()];
                for p in params {
                    fp_params.push(self.c_type(p));
                }
                writeln!(
                    self.decls,
                    "typedef struct {{ {} (*fn)({}); el_closure_env_hdr* env; }} el_fn_{};",
                    ret_c,
                    fp_params.join(", "),
                    key
                )
                .unwrap();
                writeln!(
                    self.decls,
                    "static inline void el_fn_{}_free(el_fn_{}* f) {{\n    if (f->env) {{\n#if defined(__TINYC__)\n        if (--f->env->rc == 0) {{\n#else\n        if (__sync_sub_and_fetch(&f->env->rc, 1) == 0) {{\n#endif\n            if (f->env->free_fn) f->env->free_fn((void*)f->env);\n            free((void*)f->env);\n        }}\n        f->env = NULL;\n    }}\n    f->fn = NULL;\n}}\nstatic inline el_fn_{} el_fn_{}_clone(el_fn_{} f) {{\n    if (f.env) {{\n#if defined(__TINYC__)\n        ++f.env->rc;\n#else\n        __sync_add_and_fetch(&f.env->rc, 1);\n#endif\n    }}\n    return f;\n}}",
                    key, key, key, key, key
                )
                .unwrap();
            }
            _ => {}
        }
    }

    fn emit_clone_helper_decl(&mut self, ty: &Type, emitted: &mut HashSet<String>) {
        if !self.is_ty_owned(ty) {
            return;
        }
        let mangled = self.mangle(ty);
        if !emitted.insert(mangled.clone()) {
            return;
        }
        let ct = self.c_type(ty);
        writeln!(
            self.decls,
            "static inline {} el_clone_{}({} v);",
            ct, mangled, ct
        )
        .unwrap();
        match ty {
            Type::List(inner) => self.emit_clone_helper_decl(inner, emitted),
            Type::Array(inner, _) => self.emit_clone_helper_decl(inner, emitted),
            Type::Map(k, v) => {
                self.emit_clone_helper_decl(k, emitted);
                self.emit_clone_helper_decl(v, emitted);
            }
            Type::Result(inner) => self.emit_clone_helper_decl(inner, emitted),
            Type::Chan(inner) => self.emit_clone_helper_decl(inner, emitted),
            Type::Mutex(inner) => self.emit_clone_helper_decl(inner, emitted),
            Type::RwLock(inner) => self.emit_clone_helper_decl(inner, emitted),
            Type::Struct { module_idx, name } => {
                let sinfo = self
                    .checked
                    .all_structs
                    .get(&(*module_idx, name.clone()))
                    .unwrap()
                    .clone();
                for (_, fty) in &sinfo.fields {
                    self.emit_clone_helper_decl(fty, emitted);
                }
            }
            Type::Enum { module_idx, name } => {
                let einfo = self
                    .checked
                    .all_enums
                    .get(&(*module_idx, name.clone()))
                    .unwrap()
                    .clone();
                for v in &einfo.variants {
                    for (_, fty) in &v.fields {
                        self.emit_clone_helper_decl(fty, emitted);
                    }
                }
            }
            Type::Fn { params, ret } => {
                for p in params {
                    self.emit_clone_helper_decl(p, emitted);
                }
                self.emit_clone_helper_decl(ret, emitted);
            }
            _ => {}
        }
    }

    fn emit_clone_helper_body(&mut self, ty: &Type, emitted: &mut HashSet<String>) {
        if !self.is_ty_owned(ty) {
            return;
        }
        let mangled = self.mangle(ty);
        if !emitted.insert(mangled.clone()) {
            return;
        }
        match ty {
            Type::List(inner) => self.emit_clone_helper_body(inner, emitted),
            Type::Array(inner, _) => self.emit_clone_helper_body(inner, emitted),
            Type::Map(k, v) => {
                self.emit_clone_helper_body(k, emitted);
                self.emit_clone_helper_body(v, emitted);
            }
            Type::Result(inner) => self.emit_clone_helper_body(inner, emitted),
            Type::Chan(inner) => self.emit_clone_helper_body(inner, emitted),
            Type::Mutex(inner) => self.emit_clone_helper_body(inner, emitted),
            Type::RwLock(inner) => self.emit_clone_helper_body(inner, emitted),
            Type::Struct { module_idx, name } => {
                let sinfo = self
                    .checked
                    .all_structs
                    .get(&(*module_idx, name.clone()))
                    .unwrap()
                    .clone();
                for (_, fty) in &sinfo.fields {
                    self.emit_clone_helper_body(fty, emitted);
                }
            }
            Type::Enum { module_idx, name } => {
                let einfo = self
                    .checked
                    .all_enums
                    .get(&(*module_idx, name.clone()))
                    .unwrap()
                    .clone();
                for v in &einfo.variants {
                    for (_, fty) in &v.fields {
                        self.emit_clone_helper_body(fty, emitted);
                    }
                }
            }
            Type::Fn { params, ret } => {
                for p in params {
                    self.emit_clone_helper_body(p, emitted);
                }
                self.emit_clone_helper_body(ret, emitted);
            }
            _ => {}
        }
        let ct = self.c_type(ty);
        writeln!(
            self.decls,
            "static inline {} el_clone_{}({} v) {{",
            ct, mangled, ct
        )
        .unwrap();
        match ty {
            Type::Str => {
                writeln!(
                    self.decls,
                    "    if (!v.data) return (el_str){{0}};\n    return el_str_copy_c(v.data, v.len);"
                )
                .unwrap();
            }
            Type::List(inner) => {
                let lname = format!("el_list_{}", self.mangle(inner));
                let item_c = self.format_clone_expr("v.data[i]", inner);
                writeln!(
                    self.decls,
                    "    {} out = {{0}};\n    for (int64_t i = 0; i < v.len; i++) {{\n        {}_push(&out, {});\n    }}\n    return out;",
                    lname, lname, item_c
                )
                .unwrap();
            }
            Type::Array(inner, len) => {
                let item_c = self.format_clone_expr("v.data[i]", inner);
                writeln!(
                    self.decls,
                    "    {} out = {{0}};\n    for (int64_t i = 0; i < (int64_t){}; i++) {{\n        out.data[i] = {};\n    }}\n    return out;",
                    ct, len, item_c
                )
                .unwrap();
            }
            Type::Map(k, v) => {
                let kv = format!("{}_{}", self.mangle(k), self.mangle(v));
                let val_c = self.format_clone_expr("v.entries[i].val", v);
                writeln!(
                    self.decls,
                    "    el_map_{} out = {{0}};\n    for (int64_t i = 0; i < v.count; i++) {{\n        if (v.entries[i].active) {{\n            el_map_{}_set(&out, v.entries[i].key, {});\n        }}\n    }}\n    return out;",
                    kv, kv, val_c
                )
                .unwrap();
            }
            Type::Result(inner) => {
                let ok_c = self.format_clone_expr("v.value", inner);
                writeln!(
                    self.decls,
                    "    {} out = {{0}};\n    out.ok = v.ok;\n    if (v.ok) {{ out.value = {}; }}\n    else {{ out.err = v.err.data ? el_str_copy_c(v.err.data, v.err.len) : (el_str){{0}}; }}\n    return out;",
                    ct, ok_c
                )
                .unwrap();
            }
            Type::Struct { module_idx, name } => {
                let sinfo = self
                    .checked
                    .all_structs
                    .get(&(*module_idx, name.clone()))
                    .unwrap()
                    .clone();
                writeln!(self.decls, "    {} out = v;", ct).unwrap();
                for (fname, fty) in &sinfo.fields {
                    if self.is_ty_owned(fty) {
                        let fc = self.format_clone_expr(&format!("v.{}", fname), fty);
                        writeln!(self.decls, "    out.{} = {};", fname, fc).unwrap();
                    }
                }
                writeln!(self.decls, "    return out;").unwrap();
            }
            Type::Enum { module_idx, name } => {
                let cname = self.enum_c_name(*module_idx, name);
                let einfo = self
                    .checked
                    .all_enums
                    .get(&(*module_idx, name.clone()))
                    .unwrap()
                    .clone();
                writeln!(self.decls, "    {} out = v;\n    switch (v.tag) {{", ct).unwrap();
                for v in &einfo.variants {
                    if v.fields.iter().any(|(_, t)| self.is_ty_owned(t)) {
                        writeln!(self.decls, "        case {}_{}:", cname, v.name).unwrap();
                        for (fname, fty) in &v.fields {
                            if self.is_ty_owned(fty) {
                                let fc = self.format_clone_expr(
                                    &format!("v.data.{}.{}", v.name, fname),
                                    fty,
                                );
                                writeln!(
                                    self.decls,
                                    "            out.data.{}.{} = {};",
                                    v.name, fname, fc
                                )
                                .unwrap();
                            }
                        }
                        writeln!(self.decls, "            break;").unwrap();
                    }
                }
                writeln!(self.decls, "        default: break;\n    }}\n    return out;").unwrap();
            }
            Type::Fn { .. } => {
                writeln!(self.decls, "    return el_fn_{}_clone(v);", mangled).unwrap();
            }
            Type::Chan(inner) => {
                writeln!(
                    self.decls,
                    "    return el_chan_{}_clone(v);",
                    self.mangle(inner)
                )
                .unwrap();
            }
            Type::Mutex(inner) => {
                writeln!(
                    self.decls,
                    "    return el_mutex_{}_clone(v);",
                    self.mangle(inner)
                )
                .unwrap();
            }
            Type::RwLock(inner) => {
                writeln!(
                    self.decls,
                    "    return el_rwlock_{}_clone(v);",
                    self.mangle(inner)
                )
                .unwrap();
            }
            _ => writeln!(self.decls, "    return v;").unwrap(),
        }
        writeln!(self.decls, "}}").unwrap();
    }

    fn emit_program(&mut self) {
        self.collect_all_types();

        // 1. Forward-declare structs, enums (with tags), lists, and maps
        for m_idx in 0..self.programs.len() {
            for item in &self.programs[m_idx].items {
                match item {
                    TopItem::Struct(s) if s.type_params.is_empty() => {
                        let cname = self.struct_c_name(m_idx, &s.name);
                        writeln!(self.decls, "typedef struct {} {};", cname, cname).unwrap();
                    }
                    TopItem::Enum(e) if e.type_params.is_empty() => {
                        let cname = self.enum_c_name(m_idx, &e.name);
                        writeln!(self.decls, "typedef struct {} {};", cname, cname).unwrap();
                        let einfo = self
                            .checked
                            .all_enums
                            .get(&(m_idx, e.name.clone()))
                            .unwrap();
                        write!(self.decls, "typedef enum {{ ").unwrap();
                        for (idx, v) in einfo.variants.iter().enumerate() {
                            if idx > 0 {
                                write!(self.decls, ", ").unwrap();
                            }
                            write!(self.decls, "{}_{} = {}", cname, v.name, idx).unwrap();
                        }
                        writeln!(self.decls, " }} {}_tag;", cname).unwrap();
                    }
                    _ => {}
                }
            }
        }
        let list_keys: Vec<_> = self.list_types.iter().cloned().collect();
        for key in &list_keys {
            writeln!(
                self.decls,
                "typedef struct el_list_{}_s el_list_{};",
                key, key
            )
            .unwrap();
        }
        let map_keys: Vec<_> = self.map_types.iter().cloned().collect();
        for key in &map_keys {
            writeln!(
                self.decls,
                "typedef struct el_map_entry_{} el_map_entry_{};\ntypedef struct {{ el_map_entry_{}* entries; int32_t* buckets; int64_t len; int64_t count; int64_t ecap; int64_t bcap; int64_t tombstones; }} el_map_{};",
                key, key, key, key
            )
            .unwrap();
        }
        let chan_keys: Vec<_> = self.chan_types.iter().cloned().collect();
        for key in &chan_keys {
            writeln!(
                self.decls,
                "typedef struct el_chan_{key}_impl el_chan_{key}_impl;\ntypedef struct {{ el_chan_{key}_impl* ptr; }} el_chan_{key};",
                key = key
            )
            .unwrap();
        }
        let mutex_keys: Vec<_> = self.mutex_types.iter().cloned().collect();
        for key in &mutex_keys {
            writeln!(
                self.decls,
                "typedef struct el_mutex_{key}_impl el_mutex_{key}_impl;\ntypedef struct {{ el_mutex_{key}_impl* ptr; }} el_mutex_{key};",
                key = key
            )
            .unwrap();
        }
        let rwlock_keys: Vec<_> = self.rwlock_types.iter().cloned().collect();
        for key in &rwlock_keys {
            writeln!(
                self.decls,
                "typedef struct el_rwlock_{key}_impl el_rwlock_{key}_impl;\ntypedef struct {{ el_rwlock_{key}_impl* ptr; }} el_rwlock_{key};",
                key = key
            )
            .unwrap();
        }

        // 2. Emit composite struct/enum/array/Result value layouts in dependency order
        let mut emitted_layouts = HashSet::new();
        let arr_keys: Vec<_> = self.array_types.iter().cloned().collect();
        for key in &arr_keys {
            let (inner, len) = self.array_type_map.get(key).unwrap().clone();
            self.emit_composite_layout(&Type::Array(Box::new(inner), len), &mut emitted_layouts);
        }
        for m_idx in 0..self.programs.len() {
            for item in &self.programs[m_idx].items {
                match item {
                    TopItem::Struct(s) if s.type_params.is_empty() => {
                        self.emit_composite_layout(
                            &Type::Struct {
                                module_idx: m_idx,
                                name: s.name.clone(),
                            },
                            &mut emitted_layouts,
                        );
                    }
                    TopItem::Enum(e) if e.type_params.is_empty() => {
                        self.emit_composite_layout(
                            &Type::Enum {
                                module_idx: m_idx,
                                name: e.name.clone(),
                            },
                            &mut emitted_layouts,
                        );
                    }
                    _ => {}
                }
            }
        }
        let res_keys: Vec<_> = self.result_types.iter().cloned().collect();
        for key in &res_keys {
            let inner = self.result_type_map.get(key).unwrap().clone();
            self.emit_composite_layout(&Type::Result(Box::new(inner)), &mut emitted_layouts);
        }
        let fn_keys: Vec<_> = self.fn_types.iter().cloned().collect();
        for key in &fn_keys {
            let (params, ret) = self.fn_type_map.get(key).unwrap().clone();
            self.emit_composite_layout(
                &Type::Fn {
                    params,
                    ret: Box::new(ret),
                },
                &mut emitted_layouts,
            );
        }

        // 3. Complete list and map slot definitions now that all value layouts are complete
        for key in &list_keys {
            let inner = self.list_type_map.get(key).unwrap().clone();
            let elem_c = self.c_type(&inner);
            writeln!(
                self.decls,
                "struct el_list_{}_s {{ {}* data; int64_t len; int64_t cap; }};",
                key, elem_c
            )
            .unwrap();
        }
        for key in &map_keys {
            let (kt, vt) = self.map_type_map.get(key).unwrap().clone();
            let kc = self.c_type(&kt);
            let vc = self.c_type(&vt);
            writeln!(
                self.decls,
                "struct el_map_entry_{} {{ bool active; {} key; {} val; }};",
                key, kc, vc
            )
            .unwrap();
        }

        // 4. Forward-declare all _free and _clone prototypes so mutual recursion compiles cleanly
        for m_idx in 0..self.programs.len() {
            for item in &self.programs[m_idx].items {
                if let TopItem::Struct(s) = item {
                    if !s.type_params.is_empty() {
                        continue;
                    }
                    let ty = Type::Struct {
                        module_idx: m_idx,
                        name: s.name.clone(),
                    };
                    let cname = self.struct_c_name(m_idx, &s.name);
                    writeln!(
                        self.decls,
                        "static inline bool el_struct_{}_eq({} a, {} b);",
                        cname, cname, cname
                    )
                    .unwrap();
                    if self.is_ty_owned(&ty) {
                        writeln!(
                            self.decls,
                            "static inline void el_struct_{}_free({}* s);",
                            cname, cname
                        )
                        .unwrap();
                    }
                } else if let TopItem::Enum(e) = item {
                    if !e.type_params.is_empty() {
                        continue;
                    }
                    let ty = Type::Enum {
                        module_idx: m_idx,
                        name: e.name.clone(),
                    };
                    let cname = self.enum_c_name(m_idx, &e.name);
                    writeln!(
                        self.decls,
                        "static inline bool el_enum_{}_eq({} a, {} b);",
                        cname, cname, cname
                    )
                    .unwrap();
                    if self.is_ty_owned(&ty) {
                        writeln!(
                            self.decls,
                            "static inline void el_enum_{}_free({}* e);",
                            cname, cname
                        )
                        .unwrap();
                    }
                }
            }
        }
        for key in &arr_keys {
            let (inner, _) = self.array_type_map.get(key).unwrap().clone();
            if self.is_ty_owned(&inner) {
                writeln!(
                    self.decls,
                    "static inline void el_arr_{}_free(el_arr_{}* a);",
                    key, key
                )
                .unwrap();
            }
        }
        for key in &list_keys {
            writeln!(
                self.decls,
                "static inline void el_list_{}_free(el_list_{}* l);",
                key, key
            )
            .unwrap();
        }
        for key in &res_keys {
            writeln!(
                self.decls,
                "static inline void el_res_{}_free(el_res_{}* r);",
                key, key
            )
            .unwrap();
        }
        for key in &map_keys {
            let (kt, vt) = self.map_type_map.get(key).unwrap().clone();
            let kc = self.c_type(&kt);
            let vc = self.c_type(&vt);
            writeln!(
                self.decls,
                "static inline void el_map_{}_set(el_map_{}* m, {} k, {} v);\nstatic inline void el_map_{}_free(el_map_{}* m);",
                key, key, kc, vc, key, key
            )
            .unwrap();
        }
        let mut clone_decls = HashSet::new();
        for key in &map_keys {
            let (kt, vt) = self.map_type_map.get(key).unwrap().clone();
            self.emit_clone_helper_decl(&kt, &mut clone_decls);
            self.emit_clone_helper_decl(&vt, &mut clone_decls);
        }
        for m_idx in 0..=self.module_idx {
            let caps: Vec<Type> = self.checked.modules[m_idx]
                .closures
                .values()
                .flat_map(|cm| cm.captures.iter().map(|(_, t)| t.clone()))
                .collect();
            for cty in caps {
                if !matches!(cty, Type::Trait { .. }) {
                    self.emit_clone_helper_decl(&cty, &mut clone_decls);
                }
            }
        }
        for key in &chan_keys {
            let inner = self.chan_type_map.get(key).unwrap().clone();
            writeln!(
                self.decls,
                "static inline void el_chan_{key}_free(el_chan_{key}* c);\nstatic inline el_chan_{key} el_chan_{key}_clone(el_chan_{key} c);",
                key = key
            )
            .unwrap();
            self.emit_clone_helper_decl(&Type::Chan(Box::new(inner)), &mut clone_decls);
        }
        for key in &mutex_keys {
            let inner = self.mutex_type_map.get(key).unwrap().clone();
            writeln!(
                self.decls,
                "static inline void el_mutex_{key}_free(el_mutex_{key}* c);\nstatic inline el_mutex_{key} el_mutex_{key}_clone(el_mutex_{key} c);",
                key = key
            )
            .unwrap();
            self.emit_clone_helper_decl(&inner, &mut clone_decls);
            self.emit_clone_helper_decl(&Type::Mutex(Box::new(inner)), &mut clone_decls);
        }
        for key in &rwlock_keys {
            let inner = self.rwlock_type_map.get(key).unwrap().clone();
            writeln!(
                self.decls,
                "static inline void el_rwlock_{key}_free(el_rwlock_{key}* c);\nstatic inline el_rwlock_{key} el_rwlock_{key}_clone(el_rwlock_{key} c);",
                key = key
            )
            .unwrap();
            self.emit_clone_helper_decl(&inner, &mut clone_decls);
            self.emit_clone_helper_decl(&Type::RwLock(Box::new(inner)), &mut clone_decls);
        }
        for m_idx in 0..=self.module_idx {
            let async_ptys: Vec<Type> = self.checked.modules[m_idx]
                .functions
                .values()
                .filter(|sig| sig.is_async)
                .flat_map(|sig| {
                    sig.params
                        .iter()
                        .filter(|(_, m, t)| *m == ParamMode::Read && !matches!(t, Type::Trait { .. }))
                        .map(|(_, _, t)| t.clone())
                })
                .collect();
            for pty in async_ptys {
                self.emit_clone_helper_decl(&pty, &mut clone_decls);
            }
        }
        for key in &arr_keys {
            let (inner, len) = self.array_type_map.get(key).unwrap().clone();
            let ty = Type::Array(Box::new(inner), len);
            if self.can_print_ty(&ty) {
                let ct = self.c_type(&ty);
                writeln!(self.decls, "static inline void el_print_{}({} v);", self.mangle(&ty), ct).unwrap();
            }
        }
        for key in &list_keys {
            let inner = self.list_type_map.get(key).unwrap().clone();
            let ty = Type::List(Box::new(inner));
            if self.can_print_ty(&ty) {
                let ct = self.c_type(&ty);
                writeln!(self.decls, "static inline void el_print_{}({} v);", self.mangle(&ty), ct).unwrap();
            }
        }
        for key in &map_keys {
            let (kt, vt) = self.map_type_map.get(key).unwrap().clone();
            let ty = Type::Map(Box::new(kt), Box::new(vt));
            if self.can_print_ty(&ty) {
                let ct = self.c_type(&ty);
                writeln!(self.decls, "static inline void el_print_{}({} v);", self.mangle(&ty), ct).unwrap();
            }
        }
        for m_idx in 0..self.programs.len() {
            for item in &self.programs[m_idx].items {
                if let TopItem::Struct(s) = item {
                    if !s.type_params.is_empty() {
                        continue;
                    }
                    let ty = Type::Struct {
                        module_idx: m_idx,
                        name: s.name.clone(),
                    };
                    if self.can_print_ty(&ty) {
                        let cname = self.struct_c_name(m_idx, &s.name);
                        writeln!(self.decls, "static inline void el_print_{}({} v);", self.mangle(&ty), cname).unwrap();
                    }
                } else if let TopItem::Enum(e) = item {
                    if !e.type_params.is_empty() {
                        continue;
                    }
                    let ty = Type::Enum {
                        module_idx: m_idx,
                        name: e.name.clone(),
                    };
                    if self.can_print_ty(&ty) {
                        let cname = self.enum_c_name(m_idx, &e.name);
                        writeln!(self.decls, "static inline void el_print_{}({} v);", self.mangle(&ty), cname).unwrap();
                    }
                }
            }
        }

        // Emit Thread[T] and Future[T] wait handles
        let thr_keys: Vec<_> = self.thread_types.iter().cloned().collect();
        let thr_map = self.thread_type_map.clone();
        self.emit_wait_handle_runtime("el_thread", "join", "thread", &thr_keys, &thr_map);

        let fut_keys: Vec<_> = self.future_types.iter().cloned().collect();
        let fut_map = self.future_type_map.clone();
        self.emit_wait_handle_runtime("el_future", "await", "future", &fut_keys, &fut_map);

        // Emit Chan[T] implementations
        for key in &chan_keys {
            let inner = self.chan_type_map.get(key).unwrap().clone();
            let ict = self.c_type(&inner);
            let cname = format!("el_chan_{}", key);
            let iname = format!("el_chan_{}_impl", key);
            let rname = format!("el_res_{}", key);
            let free_item = self.format_free_stmt("item", &inner);
            let free_val = self.format_free_stmt("val", &inner);
            writeln!(
                self.decls,
                "struct {iname} {{
    int64_t rc;
    pthread_mutex_t mu;
    pthread_cond_t not_empty;
    pthread_cond_t not_full;
    {ict}* buf;
    int64_t cap;
    int64_t buf_cap;
    int64_t head;
    int64_t count;
    bool closed;
}};
static inline {cname} {cname}_new(int64_t cap) {{
    if (cap < 0) {{
        fprintf(stderr, \"ELang runtime error: Chan capacity cannot be negative (%lld)\\n\", (long long)cap);
        exit(1);
    }}
    {iname}* p = ({iname}*)calloc(1, sizeof({iname}));
    if (!p) {{ fprintf(stderr, \"ELang runtime error: out of memory\\n\"); exit(1); }}
    p->rc = 1;
    pthread_mutex_init(&p->mu, NULL);
    pthread_cond_init(&p->not_empty, NULL);
    pthread_cond_init(&p->not_full, NULL);
    p->cap = cap;
    p->buf_cap = (cap > 0) ? cap : 16;
    p->buf = ({ict}*)calloc((size_t)p->buf_cap, sizeof({ict}));
    if (!p->buf) {{ fprintf(stderr, \"ELang runtime error: out of memory\\n\"); exit(1); }}
    return ({cname}){{ .ptr = p }};
}}
static inline {cname} {cname}_clone({cname} c) {{
    if (c.ptr) {{
#if defined(__TINYC__)
        ++c.ptr->rc;
#else
        __sync_add_and_fetch(&c.ptr->rc, 1);
#endif
    }}
    return c;
}}
static inline void {cname}_free({cname}* c) {{
    if (c->ptr) {{
#if defined(__TINYC__)
        if (--c->ptr->rc == 0) {{
#else
        if (__sync_sub_and_fetch(&c->ptr->rc, 1) == 0) {{
#endif
            while (c->ptr->count > 0) {{
                {ict} item = c->ptr->buf[c->ptr->head];
                c->ptr->head = (c->ptr->head + 1) % c->ptr->buf_cap;
                c->ptr->count--;
                {free_item}
            }}
            free(c->ptr->buf);
            pthread_mutex_destroy(&c->ptr->mu);
            pthread_cond_destroy(&c->ptr->not_empty);
            pthread_cond_destroy(&c->ptr->not_full);
            free(c->ptr);
        }}
        c->ptr = NULL;
    }}
}}
static inline bool {cname}_send({cname} c, {ict} val) {{
    {iname}* p = c.ptr;
    if (!p) return false;
    pthread_mutex_lock(&p->mu);
    if (p->cap > 0) {{
        while (!p->closed && p->count >= p->cap) {{
            pthread_cond_wait(&p->not_full, &p->mu);
        }}
    }}
    if (p->closed) {{
        pthread_mutex_unlock(&p->mu);
        {free_val}
        return false;
    }}
    if (p->count == p->buf_cap) {{
        int64_t new_cap = p->buf_cap * 2;
        {ict}* nbuf = ({ict}*)malloc((size_t)new_cap * sizeof({ict}));
        if (!nbuf) {{ fprintf(stderr, \"ELang runtime error: out of memory\\n\"); exit(1); }}
        for (int64_t i = 0; i < p->count; i++) {{
            nbuf[i] = p->buf[(p->head + i) % p->buf_cap];
        }}
        free(p->buf);
        p->buf = nbuf;
        p->head = 0;
        p->buf_cap = new_cap;
    }}
    int64_t tail = (p->head + p->count) % p->buf_cap;
    p->buf[tail] = val;
    p->count++;
    pthread_cond_signal(&p->not_empty);
    pthread_mutex_unlock(&p->mu);
    return true;
}}
static inline {rname} {cname}_recv({cname} c) {{
    {iname}* p = c.ptr;
    if (!p) return ({rname}){{ .ok = false, .value = {{0}}, .err = el_str_lit(\"channel closed\", 14) }};
    pthread_mutex_lock(&p->mu);
    while (p->count == 0 && !p->closed) {{
        pthread_cond_wait(&p->not_empty, &p->mu);
    }}
    if (p->count == 0 && p->closed) {{
        pthread_mutex_unlock(&p->mu);
        return ({rname}){{ .ok = false, .value = {{0}}, .err = el_str_lit(\"channel closed\", 14) }};
    }}
    {ict} item = p->buf[p->head];
    p->head = (p->head + 1) % p->buf_cap;
    p->count--;
    if (p->cap > 0) pthread_cond_signal(&p->not_full);
    pthread_mutex_unlock(&p->mu);
    return ({rname}){{ .ok = true, .value = item, .err = {{0}} }};
}}
static inline {rname} {cname}_try_recv({cname} c) {{
    {iname}* p = c.ptr;
    if (!p) return ({rname}){{ .ok = false, .value = {{0}}, .err = el_str_lit(\"channel closed\", 14) }};
    pthread_mutex_lock(&p->mu);
    if (p->count == 0) {{
        bool is_closed = p->closed;
        pthread_mutex_unlock(&p->mu);
        if (is_closed) return ({rname}){{ .ok = false, .value = {{0}}, .err = el_str_lit(\"channel closed\", 14) }};
        return ({rname}){{ .ok = false, .value = {{0}}, .err = el_str_lit(\"channel empty\", 13) }};
    }}
    {ict} item = p->buf[p->head];
    p->head = (p->head + 1) % p->buf_cap;
    p->count--;
    if (p->cap > 0) pthread_cond_signal(&p->not_full);
    pthread_mutex_unlock(&p->mu);
    return ({rname}){{ .ok = true, .value = item, .err = {{0}} }};
}}
static inline void {cname}_close({cname} c) {{
    {iname}* p = c.ptr;
    if (!p) return;
    pthread_mutex_lock(&p->mu);
    p->closed = true;
    pthread_cond_broadcast(&p->not_empty);
    pthread_cond_broadcast(&p->not_full);
    pthread_mutex_unlock(&p->mu);
}}"
            )
            .unwrap();
        }

        // 5. Emit _free bodies for structs, enums, arrays
        for m_idx in 0..self.programs.len() {
            for item in &self.programs[m_idx].items {
                if let TopItem::Struct(s) = item {
                    if !s.type_params.is_empty() {
                        continue;
                    }
                    let st_ty = Type::Struct {
                        module_idx: m_idx,
                        name: s.name.clone(),
                    };
                    let cname = self.struct_c_name(m_idx, &s.name);
                    let sinfo = self
                        .checked
                        .all_structs
                        .get(&(m_idx, s.name.clone()))
                        .unwrap()
                        .clone();
                    writeln!(
                        self.decls,
                        "static inline bool el_struct_{}_eq({} a, {} b) {{",
                        cname, cname, cname
                    )
                    .unwrap();
                    for (fname, fty) in &sinfo.fields {
                        let neq = self.format_not_eq_return_false(
                            &format!("a.{}", fname),
                            &format!("b.{}", fname),
                            fty,
                            "    ",
                        );
                        writeln!(self.decls, "{}", neq).unwrap();
                    }
                    writeln!(self.decls, "    return true;\n}}").unwrap();
                    if self.is_ty_owned(&st_ty) {
                        writeln!(
                            self.decls,
                            "static inline void el_struct_{}_free({}* s) {{",
                            cname, cname
                        )
                        .unwrap();
                        for (fname, fty) in &sinfo.fields {
                            let stmt = self.format_free_stmt(&format!("s->{}", fname), fty);
                            if !stmt.is_empty() {
                                writeln!(self.decls, "    {}", stmt).unwrap();
                            }
                        }
                        writeln!(self.decls, "}}").unwrap();
                    }
                } else if let TopItem::Enum(e) = item {
                    if !e.type_params.is_empty() {
                        continue;
                    }
                    let cname = self.enum_c_name(m_idx, &e.name);
                    let einfo = self
                        .checked
                        .all_enums
                        .get(&(m_idx, e.name.clone()))
                        .unwrap()
                        .clone();
                    writeln!(
                        self.decls,
                        "static inline bool el_enum_{}_eq({} a, {} b) {{\n    if (a.tag != b.tag) return false;\n    switch (a.tag) {{",
                        cname, cname, cname
                    )
                    .unwrap();
                    for v in &einfo.variants {
                        if !v.fields.is_empty() {
                            writeln!(self.decls, "        case {}_{}:", cname, v.name).unwrap();
                            for (fname, fty) in &v.fields {
                                let lhs = format!("a.data.{}.{}", v.name, fname);
                                let rhs = format!("b.data.{}.{}", v.name, fname);
                                let neq =
                                    self.format_not_eq_return_false(&lhs, &rhs, fty, "            ");
                                writeln!(self.decls, "{}", neq).unwrap();
                            }
                            writeln!(self.decls, "            return true;").unwrap();
                        }
                    }
                    writeln!(self.decls, "        default: return true;\n    }}\n}}").unwrap();

                    let en_ty = Type::Enum {
                        module_idx: m_idx,
                        name: e.name.clone(),
                    };
                    if self.is_ty_owned(&en_ty) {
                        writeln!(
                            self.decls,
                            "static inline void el_enum_{}_free({}* e) {{\n    switch (e->tag) {{",
                            cname, cname
                        )
                        .unwrap();
                        for v in &einfo.variants {
                            if v.fields.iter().any(|(_, t)| self.is_ty_owned(t)) {
                                writeln!(self.decls, "        case {}_{}:", cname, v.name).unwrap();
                                for (fname, fty) in &v.fields {
                                    let stmt = self.format_free_stmt(
                                        &format!("e->data.{}.{}", v.name, fname),
                                        fty,
                                    );
                                    if !stmt.is_empty() {
                                        writeln!(self.decls, "            {}", stmt).unwrap();
                                    }
                                }
                                writeln!(self.decls, "            break;").unwrap();
                            }
                        }
                        writeln!(self.decls, "        default: break;\n    }}\n}}").unwrap();
                    }
                }
            }
        }

        for key in &arr_keys {
            let (inner, len) = self.array_type_map.get(key).unwrap().clone();
            let elem_c = self.c_type(&inner);
            let aname = format!("el_arr_{}", key);
            writeln!(
                self.decls,
                "static inline {} {}_get(const {}* a, int64_t idx, int line) {{
    if (idx < 0 || idx >= (int64_t){}) {{
        fprintf(stderr, \"ELang runtime error at line %d: index %lld out of bounds (len %lld)\\n\", line, (long long)idx, (long long){});
        exit(1);
    }}
    return a->data[idx];
}}
static inline void {}_set({}* a, int64_t idx, {} val, int line) {{
    if (idx < 0 || idx >= (int64_t){}) {{
        fprintf(stderr, \"ELang runtime error at line %d: index %lld out of bounds (len %lld)\\n\", line, (long long)idx, (long long){});
        exit(1);
    }}
    a->data[idx] = val;
}}",
                elem_c, aname, aname, len, len, aname, aname, elem_c, len, len
            )
            .unwrap();
            if self.is_ty_owned(&inner) {
                let fstmt = self.format_free_stmt("a->data[i]", &inner);
                writeln!(
                    self.decls,
                    "static inline void {}_free({}* a) {{\n    for (int64_t i = 0; i < (int64_t){}; i++) {{\n        {}\n    }}\n}}",
                    aname, aname, len, fstmt
                )
                .unwrap();
            }
        }

        // Emit list helpers
        for key in &list_keys {
            let inner = self.list_type_map.get(key).unwrap().clone();
            let elem_c = self.c_type(&inner);
            let lname = format!("el_list_{}", key);
            writeln!(
                self.decls,
                "static inline void {}_push({}* l, {} v) {{
    if (l->len == l->cap) {{
        int64_t ncap = l->cap == 0 ? 8 : l->cap * 2;
        l->data = ({}*)realloc(l->data, (size_t)ncap * sizeof({}));
        if (!l->data) {{ fprintf(stderr, \"ELang runtime error: out of memory\\n\"); exit(1); }}
        l->cap = ncap;
    }}
    l->data[l->len++] = v;
}}",
                lname, lname, elem_c, elem_c, elem_c
            )
            .unwrap();
            writeln!(
                self.decls,
                "static inline {} {}_pop({}* l, int line) {{
    if (l->len <= 0) {{
        fprintf(stderr, \"ELang runtime error at line %d: pop on empty list\\n\", line);
        exit(1);
    }}
    return l->data[--l->len];
}}",
                elem_c, lname, lname
            )
            .unwrap();
            writeln!(
                self.decls,
                "static inline {} {}_get(const {}* l, int64_t idx, int line) {{
    if (idx < 0 || idx >= l->len) {{
        fprintf(stderr, \"ELang runtime error at line %d: index %lld out of bounds (len %lld)\\n\", line, (long long)idx, (long long)l->len);
        exit(1);
    }}
    return l->data[idx];
}}",
                elem_c, lname, lname
            )
            .unwrap();
            writeln!(
                self.decls,
                "static inline void {}_set({}* l, int64_t idx, {} val, int line) {{
    if (idx < 0 || idx >= l->len) {{
        fprintf(stderr, \"ELang runtime error at line %d: index %lld out of bounds (len %lld)\\n\", line, (long long)idx, (long long)l->len);
        exit(1);
    }}
    l->data[idx] = val;
}}",
                lname, lname, elem_c
            )
            .unwrap();
            writeln!(self.decls, "static inline void {}_free({}* l) {{", lname, lname).unwrap();
            if self.is_ty_owned(&inner) {
                let fstmt = self.format_free_stmt("l->data[i]", &inner);
                writeln!(
                    self.decls,
                    "    for (int64_t i = 0; i < l->len; i++) {{\n        {}\n    }}",
                    fstmt
                )
                .unwrap();
            }
            writeln!(
                self.decls,
                "    free(l->data);
    l->data = NULL; l->len = 0; l->cap = 0;
}}"
            )
            .unwrap();
            if key == "str" {
                writeln!(
                    self.decls,
                    "static inline el_list_str el_args(void) {{
    el_list_str out = {{0}};
    for (int i = 0; i < el_argc; i++) {{
        const char* a = el_argv ? el_argv[i] : \"\";
        el_list_str_push(&out, el_str_copy_c(a, (int64_t)strlen(a)));
    }}
    return out;
}}
static inline el_list_str el_str_split(el_str s, el_str sep) {{
    el_list_str out = {{0}};
    if (sep.len == 0) {{
        for (int64_t i = 0; i < s.len; i++) {{
            el_list_str_push(&out, el_str_copy_c(s.data + i, 1));
        }}
        return out;
    }}
    int64_t start = 0;
    for (int64_t i = 0; i <= s.len - sep.len; ) {{
        if (memcmp(s.data + i, sep.data, (size_t)sep.len) == 0) {{
            el_list_str_push(&out, el_str_copy_c(s.data + start, i - start));
            i += sep.len;
            start = i;
        }} else {{
            i++;
        }}
    }}
    el_list_str_push(&out, el_str_copy_c(s.data + start, s.len - start));
    return out;
}}"
                )
                .unwrap();
            }
        }

        // Emit Result[T] helpers
        for key in &res_keys {
            let inner = self.result_type_map.get(key).unwrap().clone();
            let val_c = self.c_type(&inner);
            let rname = format!("el_res_{}", key);
            writeln!(
                self.decls,
                "static inline {} {}_unwrap({}* r, int line) {{
    if (!r->ok) {{
        fprintf(stderr, \"ELang runtime error at line %d: unwrap failed: %.*s\\n\", line, (int)r->err.len, r->err.data ? r->err.data : \"\");
        exit(1);
    }}
    {} val = r->value;
    r->value = ({}){{0}};
    return val;
}}",
                val_c, rname, rname, val_c, val_c
            )
            .unwrap();
            writeln!(
                self.decls,
                "static inline void {}_free({}* r) {{
    if (!r->ok) {{ el_str_free(&r->err); }}",
                rname, rname
            )
            .unwrap();
            if self.is_ty_owned(&inner) {
                let fstmt = self.format_free_stmt("r->value", &inner);
                writeln!(self.decls, "    else {{ {} }}", fstmt).unwrap();
            }
            writeln!(self.decls, "}}").unwrap();
            if key == "int" {
                writeln!(
                    self.decls,
                    "static inline el_res_int el_str_to_int(el_str s) {{
    int64_t v = 0;
    if (el_parse_i64(s, &v)) {{
        return (el_res_int){{ .ok = true, .value = v, .err = {{0}} }};
    }}
    return (el_res_int){{ .ok = false, .value = 0, .err = el_str_lit(\"invalid integer\", 15) }};
}}"
                )
                .unwrap();
            }
        }

        // Emit clone bodies and map runtime helpers
        let mut clone_bodies = HashSet::new();
        for key in &map_keys {
            let (kt, vt) = self.map_type_map.get(key).unwrap().clone();
            self.emit_clone_helper_body(&kt, &mut clone_bodies);
            self.emit_clone_helper_body(&vt, &mut clone_bodies);
        }
        for m_idx in 0..=self.module_idx {
            let caps: Vec<Type> = self.checked.modules[m_idx]
                .closures
                .values()
                .flat_map(|cm| cm.captures.iter().map(|(_, t)| t.clone()))
                .collect();
            for cty in caps {
                if !matches!(cty, Type::Trait { .. }) {
                    self.emit_clone_helper_body(&cty, &mut clone_bodies);
                }
            }
        }
        for key in &chan_keys {
            let inner = self.chan_type_map.get(key).unwrap().clone();
            self.emit_clone_helper_body(&Type::Chan(Box::new(inner)), &mut clone_bodies);
        }
        for key in &mutex_keys {
            let inner = self.mutex_type_map.get(key).unwrap().clone();
            self.emit_clone_helper_body(&inner, &mut clone_bodies);
            let ict = self.c_type(&inner);
            let mname = format!("el_mutex_{}", key);
            let iname = format!("el_mutex_{}_impl", key);
            let free_val = self.format_free_stmt("p->val", &inner);
            let clone_val = self.format_clone_expr("p->val", &inner);
            writeln!(
                self.decls,
                "struct {iname} {{
    int64_t rc;
    pthread_mutex_t mu;
    {ict} val;
}};
static inline {mname} {mname}_new({ict} init) {{
    {iname}* p = ({iname}*)calloc(1, sizeof({iname}));
    if (!p) {{ fprintf(stderr, \"ELang runtime error: out of memory\\n\"); exit(1); }}
    p->rc = 1;
    pthread_mutex_init(&p->mu, NULL);
    p->val = init;
    return ({mname}){{ .ptr = p }};
}}
static inline {mname} {mname}_clone({mname} m) {{
    if (m.ptr) {{
#if defined(__TINYC__)
        ++m.ptr->rc;
#else
        __sync_add_and_fetch(&m.ptr->rc, 1);
#endif
    }}
    return m;
}}
static inline void {mname}_free({mname}* m) {{
    if (m->ptr) {{
#if defined(__TINYC__)
        if (--m->ptr->rc == 0) {{
#else
        if (__sync_sub_and_fetch(&m->ptr->rc, 1) == 0) {{
#endif
            {iname}* p = m->ptr;
            {free_val}
            pthread_mutex_destroy(&p->mu);
            free(p);
        }}
        m->ptr = NULL;
    }}
}}
static inline {ict} {mname}_get({mname} m) {{
    {iname}* p = m.ptr;
    pthread_mutex_lock(&p->mu);
    {ict} out = {clone_val};
    pthread_mutex_unlock(&p->mu);
    return out;
}}
static inline void {mname}_set({mname} m, {ict} val) {{
    {iname}* p = m.ptr;
    pthread_mutex_lock(&p->mu);
    {free_val}
    p->val = val;
    pthread_mutex_unlock(&p->mu);
}}"
            )
            .unwrap();
            self.emit_clone_helper_body(&Type::Mutex(Box::new(inner)), &mut clone_bodies);
        }
        for key in &rwlock_keys {
            let inner = self.rwlock_type_map.get(key).unwrap().clone();
            self.emit_clone_helper_body(&inner, &mut clone_bodies);
            let ict = self.c_type(&inner);
            let rname = format!("el_rwlock_{}", key);
            let iname = format!("el_rwlock_{}_impl", key);
            let free_val = self.format_free_stmt("p->val", &inner);
            let clone_val = self.format_clone_expr("p->val", &inner);
            writeln!(
                self.decls,
                "struct {iname} {{
    int64_t rc;
    pthread_rwlock_t rw;
    {ict} val;
}};
static inline {rname} {rname}_new({ict} init) {{
    {iname}* p = ({iname}*)calloc(1, sizeof({iname}));
    if (!p) {{ fprintf(stderr, \"ELang runtime error: out of memory\\n\"); exit(1); }}
    p->rc = 1;
    pthread_rwlock_init(&p->rw, NULL);
    p->val = init;
    return ({rname}){{ .ptr = p }};
}}
static inline {rname} {rname}_clone({rname} r) {{
    if (r.ptr) {{
#if defined(__TINYC__)
        ++r.ptr->rc;
#else
        __sync_add_and_fetch(&r.ptr->rc, 1);
#endif
    }}
    return r;
}}
static inline void {rname}_free({rname}* r) {{
    if (r->ptr) {{
#if defined(__TINYC__)
        if (--r->ptr->rc == 0) {{
#else
        if (__sync_sub_and_fetch(&r->ptr->rc, 1) == 0) {{
#endif
            {iname}* p = r->ptr;
            {free_val}
            pthread_rwlock_destroy(&p->rw);
            free(p);
        }}
        r->ptr = NULL;
    }}
}}
static inline {ict} {rname}_get({rname} r) {{
    {iname}* p = r.ptr;
    pthread_rwlock_rdlock(&p->rw);
    {ict} out = {clone_val};
    pthread_rwlock_unlock(&p->rw);
    return out;
}}
static inline void {rname}_set({rname} r, {ict} val) {{
    {iname}* p = r.ptr;
    pthread_rwlock_wrlock(&p->rw);
    {free_val}
    p->val = val;
    pthread_rwlock_unlock(&p->rw);
}}"
            )
            .unwrap();
            self.emit_clone_helper_body(&Type::RwLock(Box::new(inner)), &mut clone_bodies);
        }
        for m_idx in 0..=self.module_idx {
            let async_ptys: Vec<Type> = self.checked.modules[m_idx]
                .functions
                .values()
                .filter(|sig| sig.is_async)
                .flat_map(|sig| {
                    sig.params
                        .iter()
                        .filter(|(_, m, t)| *m == ParamMode::Read && !matches!(t, Type::Trait { .. }))
                        .map(|(_, _, t)| t.clone())
                })
                .collect();
            for pty in async_ptys {
                self.emit_clone_helper_body(&pty, &mut clone_bodies);
            }
        }
        for key in &map_keys {
            let (kt, vt) = self.map_type_map.get(key).unwrap().clone();
            let kc = self.c_type(&kt);
            let vc = self.c_type(&vt);
            let km = self.mangle(&kt);
            let vm = self.mangle(&vt);
            let mname = format!("el_map_{}", key);
            let ename = format!("el_map_entry_{}", key);
            let hash_k = if kt == Type::Str {
                "el_hash_str(k)"
            } else {
                "el_hash_u64((uint64_t)k)"
            };
            let eq_expr = if kt == Type::Str {
                "el_str_eq(m->entries[ei].key, k)"
            } else {
                "(m->entries[ei].key == k)"
            };
            let clone_key = self.format_clone_expr("k", &kt);
            let clone_entry_key = self.format_clone_expr("m->entries[i].key", &kt);
            let clone_entry_val = self.format_clone_expr("m->entries[i].val", &vt);
            let clone_found_val = self.format_clone_expr("m->entries[ei].val", &vt);
            let free_k_ei = self.format_free_stmt("m->entries[ei].key", &kt);
            let free_v_ei = self.format_free_stmt("m->entries[ei].val", &vt);
            let free_k_i = self.format_free_stmt("m->entries[i].key", &kt);
            let free_v_i = self.format_free_stmt("m->entries[i].val", &vt);
            let hash_rehash = if kt == Type::Str {
                "el_hash_str(m->entries[i].key)"
            } else {
                "el_hash_u64((uint64_t)m->entries[i].key)"
            };

            writeln!(
                self.decls,
                "static inline void {mname}_rehash({mname}* m, int64_t nbcap) {{
    if (m->tombstones > 0) {{
        int64_t w = 0;
        for (int64_t i = 0; i < m->count; i++) {{
            if (m->entries[i].active) m->entries[w++] = m->entries[i];
        }}
        m->count = w;
        m->tombstones = 0;
    }}
    int32_t* nb = (int32_t*)malloc((size_t)nbcap * sizeof(int32_t));
    if (!nb) {{ fprintf(stderr, \"ELang runtime error: out of memory\\n\"); exit(1); }}
    memset(nb, 0xFF, (size_t)nbcap * sizeof(int32_t));
    uint64_t mask = (uint64_t)(nbcap - 1);
    for (int64_t i = 0; i < m->count; i++) {{
        uint64_t slot = {hash_rehash} & mask;
        while (nb[slot] >= 0) slot = (slot + 1) & mask;
        nb[slot] = (int32_t)i;
    }}
    free(m->buckets);
    m->buckets = nb;
    m->bcap = nbcap;
}}
static inline void {mname}_set({mname}* m, {kc} k, {vc} v) {{
    if (EL_UNLIKELY(m->bcap == 0 || (m->len + m->tombstones + 1) * 10 >= m->bcap * 7)) {{
        int64_t nbcap = m->bcap == 0 ? 16 : (m->len * 2 >= m->bcap ? m->bcap * 2 : m->bcap);
        {mname}_rehash(m, nbcap);
    }}
    uint64_t mask = (uint64_t)(m->bcap - 1);
    uint64_t slot = {hash_k} & mask;
    int64_t first_tomb = -1;
    while (true) {{
        int32_t ei = m->buckets[slot];
        if (ei == -1) {{
            if (EL_UNLIKELY(m->count >= INT32_MAX)) {{
                fprintf(stderr, \"ELang runtime error: map capacity limit (INT32_MAX) exceeded\\n\");
                exit(1);
            }}
            if (EL_UNLIKELY(m->count == m->ecap)) {{
                int64_t necap = m->ecap == 0 ? 8 : m->ecap * 2;
                m->entries = ({ename}*)realloc(m->entries, (size_t)necap * sizeof({ename}));
                if (!m->entries) {{ fprintf(stderr, \"ELang runtime error: out of memory\\n\"); exit(1); }}
                m->ecap = necap;
            }}
            uint64_t dst = first_tomb >= 0 ? (uint64_t)first_tomb : slot;
            if (first_tomb >= 0) m->tombstones--;
            int32_t new_idx = (int32_t)m->count++;
            m->entries[new_idx].active = true;
            m->entries[new_idx].key = {clone_key};
            m->entries[new_idx].val = v;
            m->buckets[dst] = new_idx;
            m->len++;
            return;
        }} else if (ei >= 0 && {eq_expr}) {{
            {free_v_ei}
            m->entries[ei].val = v;
            return;
        }} else if (ei == -2 && first_tomb < 0) {{
            first_tomb = (int64_t)slot;
        }}
        slot = (slot + 1) & mask;
    }}
}}
static inline int32_t {mname}_find_entry(const {mname}* m, {kc} k) {{
    if (EL_UNLIKELY(m->bcap == 0 || m->len == 0)) return -1;
    uint64_t mask = (uint64_t)(m->bcap - 1);
    uint64_t slot = {hash_k} & mask;
    while (true) {{
        int32_t ei = m->buckets[slot];
        if (ei == -1) return -1;
        if (ei >= 0 && {eq_expr}) return ei;
        slot = (slot + 1) & mask;
    }}
}}
static inline {vc} {mname}_get(const {mname}* m, {kc} k, int line) {{
    int32_t ei = {mname}_find_entry(m, k);
    if (EL_UNLIKELY(ei < 0)) {{
        fprintf(stderr, \"ELang runtime error at line %d: map key not found\\n\", line);
        exit(1);
    }}
    return m->entries[ei].val;
}}
static inline bool {mname}_contains(const {mname}* m, {kc} k) {{
    return {mname}_find_entry(m, k) >= 0;
}}
static inline el_res_{vm} {mname}_try_get(const {mname}* m, {kc} k) {{
    int32_t ei = {mname}_find_entry(m, k);
    if (ei < 0) {{
        return (el_res_{vm}){{ .ok = false, .value = {{0}}, .err = el_str_lit(\"key not found\", 13) }};
    }}
    return (el_res_{vm}){{ .ok = true, .value = {clone_found_val}, .err = {{0}} }};
}}
static inline bool {mname}_remove({mname}* m, {kc} k) {{
    if (m->bcap == 0 || m->len == 0) return false;
    uint64_t mask = (uint64_t)(m->bcap - 1);
    uint64_t slot = {hash_k} & mask;
    while (true) {{
        int32_t ei = m->buckets[slot];
        if (ei == -1) return false;
        if (ei >= 0 && {eq_expr}) {{
            {free_k_ei}
            {free_v_ei}
            m->entries[ei].active = false;
            m->entries[ei].key = ({kc}){{0}};
            m->entries[ei].val = ({vc}){{0}};
            m->buckets[slot] = -2;
            m->len--;
            m->tombstones++;
            return true;
        }}
        slot = (slot + 1) & mask;
    }}
}}
static inline el_list_{km} {mname}_keys(const {mname}* m) {{
    el_list_{km} out = {{0}};
    for (int64_t i = 0; i < m->count; i++) {{
        if (m->entries[i].active) {{
            el_list_{km}_push(&out, {clone_entry_key});
        }}
    }}
    return out;
}}
static inline el_list_{vm} {mname}_values(const {mname}* m) {{
    el_list_{vm} out = {{0}};
    for (int64_t i = 0; i < m->count; i++) {{
        if (m->entries[i].active) {{
            el_list_{vm}_push(&out, {clone_entry_val});
        }}
    }}
    return out;
}}
static inline void {mname}_free({mname}* m) {{
    for (int64_t i = 0; i < m->count; i++) {{
        if (m->entries[i].active) {{
            {free_k_i}
            {free_v_i}
        }}
    }}
    free(m->entries);
    free(m->buckets);
    m->entries = NULL; m->buckets = NULL;
    m->len = 0; m->count = 0; m->ecap = 0; m->bcap = 0; m->tombstones = 0;
}}"
            )
            .unwrap();
        }
        for m_idx in 0..self.programs.len() {
            for item in &self.programs[m_idx].items {
                if let TopItem::Struct(s) = item {
                    if !s.type_params.is_empty() {
                        continue;
                    }
                    let ty = Type::Struct {
                        module_idx: m_idx,
                        name: s.name.clone(),
                    };
                    if self.can_print_ty(&ty) {
                        let cname = self.struct_c_name(m_idx, &s.name);
                        let sinfo = self
                            .checked
                            .all_structs
                            .get(&(m_idx, s.name.clone()))
                            .unwrap()
                            .clone();
                        writeln!(
                            self.decls,
                            "static inline void el_print_{}({} v) {{\n    printf(\"{}(\");",
                            self.mangle(&ty),
                            cname,
                            s.name
                        )
                        .unwrap();
                        for (idx, (fname, fty)) in sinfo.fields.iter().enumerate() {
                            if idx > 0 {
                                writeln!(self.decls, "    printf(\", \");").unwrap();
                            }
                            let fprint = format_print_val_c(
                                &format!("v.{}", fname),
                                fty,
                                true,
                                &self.checked.all_module_prefixes,
                            );
                            writeln!(self.decls, "    printf(\"{}: \"); {}", fname, fprint).unwrap();
                        }
                        writeln!(self.decls, "    putchar(')');\n}}").unwrap();
                    }
                } else if let TopItem::Enum(e) = item {
                    if !e.type_params.is_empty() {
                        continue;
                    }
                    let ty = Type::Enum {
                        module_idx: m_idx,
                        name: e.name.clone(),
                    };
                    if self.can_print_ty(&ty) {
                        let cname = self.enum_c_name(m_idx, &e.name);
                        let einfo = self
                            .checked
                            .all_enums
                            .get(&(m_idx, e.name.clone()))
                            .unwrap()
                            .clone();
                        writeln!(
                            self.decls,
                            "static inline void el_print_{}({} v) {{\n    switch (v.tag) {{",
                            self.mangle(&ty),
                            cname
                        )
                        .unwrap();
                        for v in &einfo.variants {
                            writeln!(self.decls, "        case {}_{}:", cname, v.name).unwrap();
                            if v.fields.is_empty() {
                                writeln!(
                                    self.decls,
                                    "            printf(\"{}.{}\");\n            break;",
                                    e.name, v.name
                                )
                                .unwrap();
                            } else {
                                writeln!(
                                    self.decls,
                                    "            printf(\"{}.{}(\");",
                                    e.name, v.name
                                )
                                .unwrap();
                                for (idx, (fname, fty)) in v.fields.iter().enumerate() {
                                    if idx > 0 {
                                        writeln!(self.decls, "            printf(\", \");").unwrap();
                                    }
                                    let fprint = format_print_val_c(
                                        &format!("v.data.{}.{}", v.name, fname),
                                        fty,
                                        true,
                                        &self.checked.all_module_prefixes,
                                    );
                                    writeln!(self.decls, "            {}", fprint).unwrap();
                                }
                                writeln!(
                                    self.decls,
                                    "            putchar(')');\n            break;"
                                )
                                .unwrap();
                            }
                        }
                        writeln!(self.decls, "        default: break;\n    }}\n}}").unwrap();
                    }
                }
            }
        }
        for key in &arr_keys {
            let (inner, len) = self.array_type_map.get(key).unwrap().clone();
            let ty = Type::Array(Box::new(inner.clone()), len);
            if !self.can_print_ty(&ty) {
                continue;
            }
            let ct = self.c_type(&ty);
            let elem_print = format_print_val_c("v.data[i]", &inner, true, &self.checked.all_module_prefixes);
            writeln!(
                self.decls,
                "static inline void el_print_{}({} v) {{
    putchar('[');
    for (int64_t i = 0; i < (int64_t){}; i++) {{
        if (i > 0) printf(\", \");
        {}
    }}
    putchar(']');
}}",
                self.mangle(&ty), ct, len, elem_print
            )
            .unwrap();
        }
        for key in &list_keys {
            let inner = self.list_type_map.get(key).unwrap().clone();
            let ty = Type::List(Box::new(inner.clone()));
            if !self.can_print_ty(&ty) {
                continue;
            }
            let ct = self.c_type(&ty);
            let elem_print = format_print_val_c("v.data[i]", &inner, true, &self.checked.all_module_prefixes);
            writeln!(
                self.decls,
                "static inline void el_print_{}({} v) {{
    putchar('[');
    for (int64_t i = 0; i < v.len; i++) {{
        if (i > 0) printf(\", \");
        {}
    }}
    putchar(']');
}}",
                self.mangle(&ty), ct, elem_print
            )
            .unwrap();
        }
        for key in &map_keys {
            let (kt, vt) = self.map_type_map.get(key).unwrap().clone();
            let ty = Type::Map(Box::new(kt.clone()), Box::new(vt.clone()));
            if !self.can_print_ty(&ty) {
                continue;
            }
            let ct = self.c_type(&ty);
            let key_print = format_print_val_c("v.entries[i].key", &kt, false, &self.checked.all_module_prefixes);
            let val_print = format_print_val_c("v.entries[i].val", &vt, true, &self.checked.all_module_prefixes);
            writeln!(
                self.decls,
                "static inline void el_print_{}({} v) {{
    putchar('{{');
    bool first = true;
    for (int64_t i = 0; i < v.count; i++) {{
        if (!v.entries[i].active) continue;
        if (!first) printf(\", \");
        first = false;
        {}
        printf(\" : \");
        {}
    }}
    putchar('}}');
}}",
                self.mangle(&ty), ct, key_print, val_print
            )
            .unwrap();
        }

        if self.current_module().is_entry {
            writeln!(self.decls, "int el_argc = 0; char** el_argv = NULL;").unwrap();
        }

        // Emit extern declarations for functions and struct methods from dependency modules
        for m_idx in 0..self.module_idx {
            for item in &self.programs[m_idx].items {
                if let TopItem::Fn(f) = item {
                    if !f.type_params.is_empty() {
                        continue;
                    }
                    let sig = self.checked.modules[m_idx]
                        .functions
                        .get(&f.name)
                        .unwrap()
                        .clone();
                    if sig_is_generic(&sig) {
                        continue;
                    }
                    let ret_c = self.c_type(&sig.return_type);
                    let params_c = self.format_c_params(&sig.params);
                    let cname = self.fn_c_name(m_idx, &f.name);
                    writeln!(self.decls, "extern {} {}({});", ret_c, cname, params_c).unwrap();
                } else if let TopItem::ExternFn(ef) = item {
                    let sig = self.checked.modules[m_idx]
                        .functions
                        .get(&ef.name)
                        .unwrap()
                        .clone();
                    let ret_c = self.c_type(&sig.return_type);
                    let params_c = self.format_c_params(&sig.params);
                    writeln!(self.decls, "extern {} {}({});", ret_c, ef.name, params_c).unwrap();
                } else if let TopItem::Struct(s) = item {
                    if !s.type_params.is_empty() {
                        continue;
                    }
                    let sinfo = self
                        .checked
                        .all_structs
                        .get(&(m_idx, s.name.clone()))
                        .unwrap()
                        .clone();
                    for ms in &sinfo.methods {
                        let ret_c = self.c_type(&ms.return_type);
                        let params_c = self.format_method_c_params(m_idx, &s.name, ms);
                        let cname = self.struct_method_c_name(m_idx, &s.name, &ms.name);
                        writeln!(self.decls, "extern {} {}({});", ret_c, cname, params_c).unwrap();
                    }
                }
            }
        }

        // Emit forward declarations for this module's user/extern functions and struct methods
        for item in &self.programs[self.module_idx].items {
            match item {
                TopItem::ExternFn(ef) => {
                    let sig = self.current_module().functions.get(&ef.name).unwrap().clone();
                    let ret_c = self.c_type(&sig.return_type);
                    let params_c = self.format_c_params(&sig.params);
                    writeln!(self.decls, "extern {} {}({});", ret_c, ef.name, params_c).unwrap();
                }
                TopItem::Fn(f) => {
                    if !f.type_params.is_empty() {
                        continue;
                    }
                    let sig = self.current_module().functions.get(&f.name).unwrap().clone();
                    if sig_is_generic(&sig) {
                        continue;
                    }
                    let is_main =
                        self.current_module().is_entry && !self.opts.test_mode && f.name == "main";
                    let ret_c = if is_main {
                        "int".into()
                    } else {
                        self.c_type(&sig.return_type)
                    };
                    let params_c = if is_main && sig.params.is_empty() {
                        "int argc, char** argv".into()
                    } else {
                        self.format_c_params(&sig.params)
                    };
                    let fn_c_name = self.fn_c_name(self.module_idx, &f.name);
                    writeln!(self.decls, "{} {}({});", ret_c, fn_c_name, params_c).unwrap();
                }
                TopItem::Struct(s) => {
                    if !s.type_params.is_empty() {
                        continue;
                    }
                    let sinfo = self
                        .checked
                        .all_structs
                        .get(&(self.module_idx, s.name.clone()))
                        .unwrap()
                        .clone();
                    for ms in &sinfo.methods {
                        let ret_c = self.c_type(&ms.return_type);
                        let params_c = self.format_method_c_params(self.module_idx, &s.name, ms);
                        let cname = self.struct_method_c_name(self.module_idx, &s.name, &ms.name);
                        writeln!(self.decls, "{} {}({});", ret_c, cname, params_c).unwrap();
                    }
                }
                _ => {}
            }
        }

        // Emit struct method bodies and function bodies for this module
        for item in &self.programs[self.module_idx].items {
            if let TopItem::Struct(s) = item {
                if !s.type_params.is_empty() {
                    continue;
                }
                self.emit_struct_methods(s);
            } else if let TopItem::Fn(f) = item {
                if !f.type_params.is_empty() {
                    continue;
                }
                let sig = self.current_module().functions.get(&f.name).unwrap();
                if !sig_is_generic(sig) {
                    self.emit_fn(f);
                }
            }
        }

        // Emit implicit main() or test harness main()
        if self.current_module().is_entry && self.opts.test_mode {
            let mut tests_to_run: Vec<(usize, &TestDecl)> = Vec::new();
            for item in &self.programs[self.module_idx].items {
                if let TopItem::Test(t) = item {
                    let matches_filter = self
                        .opts
                        .test_filter
                        .as_ref()
                        .map_or(true, |flt| t.name.contains(flt.as_str()));
                    if matches_filter {
                        let idx = tests_to_run.len();
                        tests_to_run.push((idx, t));
                    }
                }
            }
            for (idx, t) in &tests_to_run {
                self.emit_line(&format!("static void el_test_{}(void) {{", idx));
                self.indent += 1;
                self.push_scope();
                self.var_types.clear();
                self.mut_params.clear();
                self.current_ret_ty = None;
                for s in &t.body {
                    self.emit_stmt(s);
                }
                self.pop_scope_and_cleanup();
                self.indent -= 1;
                self.emit_line("}");
                self.out.push('\n');
            }
            self.emit_line("int main(int argc, char** argv) {");
            self.indent += 1;
            self.emit_line("el_argc = argc; el_argv = argv;");
            self.emit_line("int el_passed = 0; int el_failed = 0;");
            for (idx, t) in &tests_to_run {
                let esc = escape_c_string(&t.name);
                self.emit_line("fflush(NULL);");
                let pid = self.fresh_tmp("pid");
                let st = self.fresh_tmp("status");
                self.emit_line(&format!("pid_t {} = fork();", pid));
                self.emit_line(&format!("if ({} == 0) {{ el_test_{}(); exit(0); }}", pid, idx));
                self.emit_line(&format!("int {} = 0; waitpid({}, &{}, 0);", st, pid, st));
                self.emit_line(&format!(
                    "if (WIFEXITED({}) && WEXITSTATUS({}) == 0) {{ el_passed++; printf(\"PASS {}\\n\"); }} else {{ el_failed++; printf(\"FAIL {}\\n\"); }}",
                    st, st, esc, esc
                ));
            }
            self.emit_line("printf(\"ELang tests: %d passed, %d failed\\n\", el_passed, el_failed);");
            self.emit_line("return el_failed == 0 ? 0 : 1;");
            self.indent -= 1;
            self.emit_line("}");
        } else if self.current_module().is_entry && !self.current_module().has_explicit_main {
            self.emit_line("int main(int argc, char** argv) {");
            self.indent += 1;
            self.emit_line("el_argc = argc; el_argv = argv;");
            self.push_scope();
            self.var_types.clear();
            self.mut_params.clear();
            self.current_ret_ty = None;
            for item in &self.programs[self.module_idx].items {
                if let TopItem::Stmt(s) = item {
                    self.emit_stmt(s);
                }
            }
            self.pop_scope_and_cleanup();
            self.emit_line("return 0;");
            self.indent -= 1;
            self.emit_line("}");
        }

        // Emit monomorphized trait-function specializations queued during codegen
        while let Some((src_mod, fname, spec_tys)) = self.pending_specs.pop() {
            self.emit_specialized_fn(src_mod, &fname, &spec_tys);
        }
    }

    fn format_method_c_params(
        &mut self,
        struct_mod: usize,
        struct_name: &str,
        ms: &MethodSig,
    ) -> String {
        let sc = self.struct_c_name(struct_mod, struct_name);
        let self_param = match ms.self_mode {
            ParamMode::Mut => format!("{}* self", sc),
            ParamMode::Read | ParamMode::Take => format!("{} self", sc),
        };
        if ms.params.is_empty() {
            self_param
        } else {
            format!("{}, {}", self_param, self.format_c_params(&ms.params))
        }
    }

    fn emit_struct_methods(&mut self, s: &StructDecl) {
        let sinfo = self
            .checked
            .all_structs
            .get(&(self.module_idx, s.name.clone()))
            .unwrap()
            .clone();
        let self_ty = Type::Struct {
            module_idx: self.module_idx,
            name: s.name.clone(),
        };
        for (mdecl, ms) in s.methods.iter().zip(sinfo.methods.iter()) {
            let ret_c = self.c_type(&ms.return_type);
            let params_c = self.format_method_c_params(self.module_idx, &s.name, ms);
            let cname = self.struct_method_c_name(self.module_idx, &s.name, &ms.name);
            self.emit_line(&format!("{} {}({}) {{", ret_c, cname, params_c));
            self.indent += 1;
            self.push_scope();
            self.var_types.clear();
            self.mut_params.clear();
            self.current_ret_ty = Some(ms.return_type.clone());
            self.var_types.insert("self".into(), self_ty.clone());
            match ms.self_mode {
                ParamMode::Mut => {
                    self.mut_params.insert("self".into());
                }
                ParamMode::Take => {
                    if self.is_ty_owned(&self_ty) {
                        self.scopes
                            .last_mut()
                            .unwrap()
                            .owned_vars
                            .push(("self".into(), self_ty.clone()));
                    }
                }
                ParamMode::Read => {}
            }
            for (pname, mode, pty) in &ms.params {
                let c_pn = c_ident(pname);
                self.var_types.insert(pname.clone(), pty.clone());
                match mode {
                    ParamMode::Mut => {
                        self.mut_params.insert(pname.clone());
                    }
                    ParamMode::Take => {
                        if self.is_ty_owned(pty) {
                            self.scopes
                                .last_mut()
                                .unwrap()
                                .owned_vars
                                .push((c_pn, pty.clone()));
                        }
                    }
                    ParamMode::Read => {}
                }
            }
            for stmt in &mdecl.body {
                self.emit_stmt(stmt);
            }
            self.pop_scope_and_cleanup();
            self.indent -= 1;
            self.emit_line("}");
            self.out.push('\n');
        }
    }

    fn spec_mangle_key(&self, spec_tys: &[Type]) -> String {
        spec_tys
            .iter()
            .map(|t| self.mangle(t))
            .collect::<Vec<_>>()
            .join("_")
    }

    fn emit_specialized_fn(&mut self, src_mod: usize, fname: &str, spec_tys: &[Type]) {
        let sig = self.checked.modules[src_mod]
            .functions
            .get(fname)
            .unwrap()
            .clone();
        let fdecl = self.programs[src_mod]
            .items
            .iter()
            .find_map(|it| match it {
                TopItem::Fn(f) if f.type_params.is_empty() && f.name == fname => Some(f),
                _ => None,
            })
            .unwrap();
        let spec_key = self.spec_mangle_key(spec_tys);
        let spec_c_name = self
            .emitted_specs
            .get(&(src_mod, fname.to_string(), spec_key))
            .unwrap()
            .clone();
        let concrete_params: Vec<(String, ParamMode, Type)> = sig
            .params
            .iter()
            .zip(spec_tys.iter())
            .map(|((pn, pm, _), ct)| (pn.clone(), *pm, ct.clone()))
            .collect();
        let ret_c = self.c_type(&sig.return_type);
        let params_c = self.format_c_params(&concrete_params);

        let prev_src = self.active_src_module;
        let prev_vars = std::mem::take(&mut self.var_types);
        let prev_muts = std::mem::take(&mut self.mut_params);
        let prev_bindings = std::mem::take(&mut self.trait_param_map);
        let prev_ret_ty = self.current_ret_ty.replace(sig.return_type.clone());
        self.active_src_module = src_mod;

        self.emit_line(&format!("static {} {}({}) {{", ret_c, spec_c_name, params_c));
        self.indent += 1;
        self.push_scope();
        for ((pname, mode, orig_ty), ct) in sig.params.iter().zip(spec_tys.iter()) {
            let c_pn = c_ident(pname);
            self.var_types.insert(pname.clone(), ct.clone());
            if matches!(orig_ty, Type::Trait { .. }) {
                self.trait_param_map.insert(pname.clone(), ct.clone());
            }
            match mode {
                ParamMode::Mut => {
                    self.mut_params.insert(pname.clone());
                }
                ParamMode::Take => {
                    if self.is_ty_owned(ct) {
                        self.scopes
                            .last_mut()
                            .unwrap()
                            .owned_vars
                            .push((c_pn, ct.clone()));
                    }
                }
                ParamMode::Read => {}
            }
        }
        for stmt in &fdecl.body {
            self.emit_stmt(stmt);
        }
        self.pop_scope_and_cleanup();
        self.indent -= 1;
        self.emit_line("}");
        self.out.push('\n');

        self.active_src_module = prev_src;
        self.var_types = prev_vars;
        self.mut_params = prev_muts;
        self.trait_param_map = prev_bindings;
        self.current_ret_ty = prev_ret_ty;
    }

    fn format_c_params(&mut self, params: &[(String, ParamMode, Type)]) -> String {
        if params.is_empty() {
            return "void".into();
        }
        params
            .iter()
            .map(|(name, mode, ty)| {
                let ct = self.c_type(ty);
                let cn = c_ident(name);
                match mode {
                    ParamMode::Mut => format!("{}* {}", ct, cn),
                    ParamMode::Read | ParamMode::Take => format!("{} {}", ct, cn),
                }
            })
            .collect::<Vec<_>>()
            .join(", ")
    }

    fn emit_fn(&mut self, f: &FnDecl) {
        let sig = self.current_module().functions.get(&f.name).unwrap().clone();
        let is_main = self.current_module().is_entry && f.name == "main";
        let ret_c = if is_main {
            "int".into()
        } else {
            self.c_type(&sig.return_type)
        };
        let params_c = if is_main && sig.params.is_empty() {
            "int argc, char** argv".into()
        } else {
            self.format_c_params(&sig.params)
        };
        let fn_c_name = self.fn_c_name(self.module_idx, &f.name);

        self.emit_line(&format!("{} {}({}) {{", ret_c, fn_c_name, params_c));
        self.indent += 1;
        if is_main && sig.params.is_empty() {
            self.emit_line("el_argc = argc; el_argv = argv;");
        }
        self.push_scope();
        self.var_types.clear();
        self.mut_params.clear();
        self.current_ret_ty = Some(sig.return_type.clone());

        for (pname, mode, pty) in &sig.params {
            let c_pn = c_ident(pname);
            self.var_types.insert(pname.clone(), pty.clone());
            match mode {
                ParamMode::Mut => {
                    self.mut_params.insert(pname.clone());
                }
                ParamMode::Take => {
                    if self.is_ty_owned(pty) {
                        self.scopes
                            .last_mut()
                            .unwrap()
                            .owned_vars
                            .push((c_pn, pty.clone()));
                    }
                }
                ParamMode::Read => {}
            }
        }

        for stmt in &f.body {
            self.emit_stmt(stmt);
        }

        self.pop_scope_and_cleanup();
        if is_main && sig.return_type == Type::Void {
            self.emit_line("return 0;");
        }
        self.indent -= 1;
        self.emit_line("}");
        self.out.push('\n');
    }

    fn infer_expr_type(&self, expr: &Expr) -> Type {
        if let ExprKind::Ident(n) = &expr.kind {
            if let Some(t) = self.trait_param_map.get(n) {
                return t.clone();
            }
        }
        if let Some(ty) = self
            .current_src_module()
            .expr_types
            .get(&(expr.span.line, expr.span.col))
        {
            if !matches!(ty, Type::Trait { .. }) {
                return ty.clone();
            }
        }
        match &expr.kind {
            ExprKind::Int(_) => Type::Int,
            ExprKind::Float(_) => Type::F64,
            ExprKind::Str(_) => Type::Str,
            ExprKind::Bool(_) => Type::Bool,
            ExprKind::Ident(n) => self.var_types.get(n).cloned().unwrap_or(Type::Int),
            ExprKind::FieldAccess { object, field, .. } => {
                if let Type::Struct { module_idx, name } = self.infer_expr_type(object) {
                    if let Some(si) = self.checked.all_structs.get(&(module_idx, name)) {
                        if let Some((_, t)) = si.fields.iter().find(|(n, _)| n == field) {
                            return t.clone();
                        }
                    }
                }
                Type::Int
            }
            ExprKind::Index { object, .. } => match self.infer_expr_type(object) {
                Type::List(inner) | Type::Array(inner, _) | Type::Ptr(inner) => *inner,
                Type::Map(_, v) => *v,
                Type::Bytes | Type::Str => Type::U8,
                _ => Type::Int,
            },
            ExprKind::CallExpr { callee, .. } => match self.infer_expr_type(callee) {
                Type::Fn { ret, .. } => *ret,
                _ => Type::Int,
            },
            ExprKind::Try(inner) => match self.infer_expr_type(inner) {
                Type::Result(t) => *t,
                _ => Type::Int,
            },
            ExprKind::Await(inner) => match self.infer_expr_type(inner) {
                Type::Future(t) => *t,
                _ => Type::Void,
            },
            _ => Type::Int,
        }
    }

    fn emit_stmt(&mut self, stmt: &Stmt) {
        match stmt {
            Stmt::Let {
                name,
                value,
                span,
                ..
            } => {
                let ty = self
                    .current_src_module()
                    .var_types
                    .get(&(span.line, span.col))
                    .cloned()
                    .unwrap_or_else(|| self.infer_expr_type(value));
                let val_c = self.emit_expr(value, Some(&ty));
                let ct = self.c_type(&ty);
                let cn = c_ident(name);
                self.emit_line(&format!("{} {} = {};", ct, cn, val_c));
                self.zero_if_moved(value, &ty);
                self.var_types.insert(name.clone(), ty.clone());
                if self.is_ty_owned(&ty) {
                    self.scopes
                        .last_mut()
                        .unwrap()
                        .owned_vars
                        .push((cn, ty));
                }
            }
            Stmt::Set {
                target,
                value,
                span,
            } => match target {
                AssignTarget::Var(name) => {
                    let ty = self.var_types.get(name).cloned().unwrap_or(Type::Int);
                    let val_c = self.emit_expr(value, Some(&ty));
                    let cn = c_ident(name);
                    let target_c = if self.mut_params.contains(name) {
                        format!("(*{})", cn)
                    } else {
                        cn
                    };
                    if self.is_ty_owned(&ty) {
                        let tmp = self.fresh_tmp("set");
                        let ct = self.c_type(&ty);
                        self.emit_line(&format!("{} {} = {};", ct, tmp, val_c));
                        self.zero_if_moved(value, &ty);
                        self.emit_free_var(&target_c, &ty);
                        self.emit_line(&format!("{} = {};", target_c, tmp));
                    } else {
                        self.emit_line(&format!("{} = {};", target_c, val_c));
                    }
                }
                AssignTarget::Field { object, field } => {
                    let obj_c = self.emit_lvalue_expr(object);
                    let fty = if let Type::Struct { module_idx, name } = self.infer_expr_type(object) {
                        self.checked
                            .all_structs
                            .get(&(module_idx, name))
                            .and_then(|s| s.fields.iter().find(|(n, _)| n == field))
                            .map(|(_, t)| t.clone())
                            .unwrap_or(Type::Int)
                    } else {
                        Type::Int
                    };
                    let val_c = self.emit_expr(value, Some(&fty));
                    self.emit_line(&format!("{}.{} = {};", obj_c, field, val_c));
                    self.zero_if_moved(value, &fty);
                }
                AssignTarget::Index { object, index } => {
                    let obj_ty = self.infer_expr_type(object);
                    let obj_c = self.emit_lvalue_expr(object);
                    let idx_c = self.emit_expr(index, Some(&Type::Int));
                    match obj_ty {
                        Type::List(inner) => {
                            let val_c = self.emit_expr(value, Some(&inner));
                            let key = self.mangle(&inner);
                            self.emit_line(&format!(
                                "el_list_{}_set(&{}, {}, {}, {});",
                                key, obj_c, idx_c, val_c, span.line
                            ));
                            self.zero_if_moved(value, &inner);
                        }
                        Type::Array(inner, len) => {
                            let val_c = self.emit_expr(value, Some(&inner));
                            if self.opts.release_unsafe {
                                self.emit_line(&format!("{}.data[{}] = {};", obj_c, idx_c, val_c));
                            } else {
                                let key = format!("{}_{}", len, self.mangle(&inner));
                                self.emit_line(&format!(
                                    "el_arr_{}_set(&{}, {}, {}, {});",
                                    key, obj_c, idx_c, val_c, span.line
                                ));
                            }
                            self.zero_if_moved(value, &inner);
                        }
                        Type::Bytes => {
                            let val_c = self.emit_expr(value, Some(&Type::U8));
                            if self.opts.release_unsafe {
                                self.emit_line(&format!("{}.data[{}] = {};", obj_c, idx_c, val_c));
                            } else {
                                self.emit_line(&format!(
                                    "el_bytes_set(&{}, {}, {}, {});",
                                    obj_c, idx_c, val_c, span.line
                                ));
                            }
                        }
                        Type::Map(k_ty, v_ty) => {
                            let val_c = self.emit_expr(value, Some(&v_ty));
                            let kv = format!("{}_{}", self.mangle(&k_ty), self.mangle(&v_ty));
                            if *k_ty == Type::Str && is_temp_owned_str(index) {
                                let ktmp = self.fresh_tmp("mkey");
                                self.emit_line(&format!("el_str {} = {};", ktmp, idx_c));
                                self.emit_line(&format!(
                                    "el_map_{}_set(&{}, {}, {});",
                                    kv, obj_c, ktmp, val_c
                                ));
                                self.emit_line(&format!("el_str_free(&{});", ktmp));
                            } else {
                                self.emit_line(&format!(
                                    "el_map_{}_set(&{}, {}, {});",
                                    kv, obj_c, idx_c, val_c
                                ));
                            }
                            self.zero_if_moved(value, &v_ty);
                        }
                        Type::Ptr(inner) => {
                            let val_c = self.emit_expr(value, Some(&inner));
                            self.emit_line(&format!("({})[{}] = {};", obj_c, idx_c, val_c));
                        }
                        _ => {}
                    }
                }
            },
            Stmt::Write { values, newline, .. } => {
                for value in values {
                    let ty = self.infer_expr_type(value);
                    let val_c = self.emit_expr(value, None);
                    match ty {
                        Type::Int => {
                            self.emit_line(&format!("printf(\"%lld\", (long long)({}));", val_c))
                        }
                        Type::I8 | Type::I16 | Type::I32 => {
                            self.emit_line(&format!("printf(\"%d\", (int)({}));", val_c))
                        }
                        Type::U8 | Type::U16 | Type::U32 => self.emit_line(&format!(
                            "printf(\"%u\", (unsigned int)({}));",
                            val_c
                        )),
                        Type::U64 => self.emit_line(&format!(
                            "printf(\"%llu\", (unsigned long long)({}));",
                            val_c
                        )),
                        Type::F32 | Type::F64 => {
                            self.emit_line(&format!("printf(\"%g\", (double)({}));", val_c))
                        }
                        Type::Bool => self.emit_line(&format!(
                            "printf(\"%s\", ({}) ? \"true\" : \"false\");",
                            val_c
                        )),
                        Type::Str => {
                            let tmp = self.fresh_tmp("write");
                            self.emit_line(&format!("el_str {} = {};", tmp, val_c));
                            self.emit_line(&format!(
                                "printf(\"%.*s\", (int){}.len, {}.data ? {}.data : \"\");",
                                tmp, tmp, tmp
                            ));
                            let needs_free = matches!(
                                value.kind,
                                ExprKind::Binary { op: BinOp::Add, .. } | ExprKind::Call { .. }
                            ) || matches!(
                                &value.kind,
                                ExprKind::MethodCall { method, .. } if method != "error"
                            );
                            if needs_free {
                                self.emit_line(&format!("el_str_free(&{});", tmp));
                            }
                        }
                        Type::List(_)
                        | Type::Array(_, _)
                        | Type::Map(_, _)
                        | Type::Struct { .. }
                        | Type::Enum { .. } => {
                            let ct = self.c_type(&ty);
                            let tmp = self.fresh_tmp("write");
                            self.emit_line(&format!("{} {} = {};", ct, tmp, val_c));
                            self.emit_line(&format!("el_print_{}({});", self.mangle(&ty), tmp));
                            let is_temp = !matches!(
                                value.kind,
                                ExprKind::Ident(_) | ExprKind::FieldAccess { .. } | ExprKind::Index { .. }
                            );
                            if is_temp && self.is_ty_owned(&ty) {
                                self.emit_free_var(&tmp, &ty);
                            }
                        }
                        _ => {}
                    }
                }
                if *newline {
                    self.emit_line("putchar('\\n');");
                } else {
                    self.emit_line("fflush(stdout);");
                }
            }
            Stmt::If {
                cond,
                then_body,
                else_body,
                ..
            } => {
                let cond_c = self.emit_expr(cond, Some(&Type::Bool));
                self.emit_line(&format!("if ({}) {{", cond_c));
                self.indent += 1;
                self.push_scope();
                for s in then_body {
                    self.emit_stmt(s);
                }
                self.pop_scope_and_cleanup();
                self.indent -= 1;
                if !else_body.is_empty() {
                    self.emit_line("} else {");
                    self.indent += 1;
                    self.push_scope();
                    for s in else_body {
                        self.emit_stmt(s);
                    }
                    self.pop_scope_and_cleanup();
                    self.indent -= 1;
                }
                self.emit_line("}");
            }
            Stmt::Match {
                expr,
                cases,
                else_body,
                ..
            } => {
                let ety = self.infer_expr_type(expr);
                let (emod, ename) = match &ety {
                    Type::Enum { module_idx, name } => (*module_idx, name.clone()),
                    _ => return,
                };
                let cname = self.enum_c_name(emod, &ename);
                let einfo = self.checked.all_enums.get(&(emod, ename)).unwrap().clone();
                let is_temp_owned = self.is_ty_owned(&ety)
                    && !matches!(
                        expr.kind,
                        ExprKind::Ident(_) | ExprKind::FieldAccess { .. } | ExprKind::Index { .. }
                    );

                self.emit_line("{");
                self.indent += 1;
                self.push_scope();
                let match_tmp = self.fresh_tmp("match");
                let ec = self.emit_expr(expr, None);
                self.emit_line(&format!("{} {} = {};", cname, match_tmp, ec));
                if is_temp_owned {
                    self.scopes
                        .last_mut()
                        .unwrap()
                        .owned_vars
                        .push((match_tmp.clone(), ety.clone()));
                }
                self.emit_line(&format!("switch ({}.tag) {{", match_tmp));
                self.indent += 1;
                for c in cases {
                    let vinfo = einfo
                        .variants
                        .iter()
                        .find(|v| v.name == c.variant)
                        .unwrap()
                        .clone();
                    self.emit_line(&format!("case {}_{}: {{", cname, c.variant));
                    self.indent += 1;
                    self.push_scope();
                    for ((bname, _), (fname, fty)) in c.bindings.iter().zip(vinfo.fields.iter()) {
                        let bct = self.c_type(fty);
                        self.emit_line(&format!(
                            "{} {} = {}.data.{}.{};",
                            bct, bname, match_tmp, c.variant, fname
                        ));
                        self.var_types.insert(bname.clone(), fty.clone());
                    }
                    for s in &c.body {
                        self.emit_stmt(s);
                    }
                    self.pop_scope_and_cleanup();
                    self.emit_line("break;");
                    self.indent -= 1;
                    self.emit_line("}");
                }
                if !else_body.is_empty() {
                    self.emit_line("default: {");
                    self.indent += 1;
                    self.push_scope();
                    for s in else_body {
                        self.emit_stmt(s);
                    }
                    self.pop_scope_and_cleanup();
                    self.emit_line("break;");
                    self.indent -= 1;
                    self.emit_line("}");
                }
                self.indent -= 1;
                self.emit_line("}");
                self.pop_scope_and_cleanup();
                self.indent -= 1;
                self.emit_line("}");
            }
            Stmt::RepeatWhile { cond, body, .. } => {
                let cond_c = self.emit_expr(cond, Some(&Type::Bool));
                self.emit_line(&format!("while ({}) {{", cond_c));
                self.indent += 1;
                self.push_scope();
                let loop_scope_idx = self.scopes.len() - 1;
                self.loop_stack.push((loop_scope_idx, None));
                for s in body {
                    self.emit_stmt(s);
                }
                self.loop_stack.pop();
                self.pop_scope_and_cleanup();
                self.indent -= 1;
                self.emit_line("}");
            }
            Stmt::RepeatIn {
                var,
                val_var,
                iter,
                body,
                ..
            } => {
                match &iter.kind {
                    ExprKind::Range { start, end } => {
                        let start_c = self.emit_expr(start, Some(&Type::Int));
                        let end_c = self.emit_expr(end, Some(&Type::Int));
                        let end_tmp = self.fresh_tmp("rend");
                        let cont_lbl = if body_has_continue(body) {
                            Some(self.fresh_tmp("cont"))
                        } else {
                            None
                        };
                        self.emit_line(&format!("int64_t {} = {};", end_tmp, end_c));
                        self.emit_line(&format!(
                            "for (int64_t {} = {}; {} <= {}; ) {{",
                            var, start_c, var, end_tmp
                        ));
                        self.indent += 1;
                        self.push_scope();
                        let loop_scope_idx = self.scopes.len() - 1;
                        self.loop_stack.push((loop_scope_idx, cont_lbl.clone()));
                        self.var_types.insert(var.clone(), Type::Int);
                        for s in body {
                            self.emit_stmt(s);
                        }
                        self.loop_stack.pop();
                        self.pop_scope_and_cleanup();
                        if let Some(lbl) = cont_lbl {
                            self.emit_line(&format!("{}:;", lbl));
                        }
                        self.emit_line(&format!("if ({} == {}) break;", var, end_tmp));
                        self.emit_line(&format!("{}++;", var));
                        self.indent -= 1;
                        self.emit_line("}");
                    }
                    _ => {
                        if let Some((map_expr, k_ty, v_ty, bind_mode)) =
                            self.try_direct_map_iter(iter, val_var.as_deref(), body)
                        {
                            self.emit_map_direct_loop(
                                map_expr,
                                &k_ty,
                                &v_ty,
                                var,
                                val_var.as_deref(),
                                bind_mode,
                                body,
                            );
                            return;
                        }
                        let iter_ty = self.infer_expr_type(iter);
                        if let Type::Chan(inner) = iter_ty {
                            let key = self.mangle(&inner);
                            self.register_chan_type(&inner);
                            let iter_c = self.emit_expr(iter, None);
                            let ch_tmp = self.fresh_tmp("iter_ch");
                            let ch_ct = self.c_type(&Type::Chan(inner.clone()));
                            let rec_tmp = self.fresh_tmp("crec");
                            let elem_ct = self.c_type(&inner);
                            let cvar = c_ident(var);
                            self.emit_line(&format!("{} {} = {};", ch_ct, ch_tmp, iter_c));
                            self.emit_line("for (;;) {");
                            self.indent += 1;
                            self.emit_line(&format!(
                                "el_res_{} {} = el_chan_{}_recv({});",
                                key, rec_tmp, key, ch_tmp
                            ));
                            self.emit_line(&format!("if (!{}.ok) break;", rec_tmp));
                            self.push_scope();
                            let loop_scope_idx = self.scopes.len() - 1;
                            self.loop_stack.push((loop_scope_idx, None));
                            self.emit_line(&format!(
                                "{} {} = {}.value;",
                                elem_ct, cvar, rec_tmp
                            ));
                            self.var_types.insert(var.clone(), (*inner).clone());
                            if self.is_ty_owned(&inner) {
                                self.scopes
                                    .last_mut()
                                    .unwrap()
                                    .owned_vars
                                    .push((cvar, (*inner).clone()));
                            }
                            for s in body {
                                self.emit_stmt(s);
                            }
                            self.loop_stack.pop();
                            self.pop_scope_and_cleanup();
                            self.indent -= 1;
                            self.emit_line("}");
                            if !matches!(iter.kind, ExprKind::Ident(_)) {
                                self.emit_line(&format!("el_chan_{}_free(&{});", key, ch_tmp));
                            }
                            return;
                        }
                        let (elem_ty, arr_len_opt) = match iter_ty {
                            Type::List(inner) => (*inner, None),
                            Type::Array(inner, len) => (*inner, Some(len)),
                            _ => (Type::Int, None),
                        };
                        let iter_c = self.emit_expr(iter, None);
                        let iter_tmp = self.fresh_tmp("iter_seq");
                        let seq_ct = match arr_len_opt {
                            Some(len) => self.c_type(&Type::Array(Box::new(elem_ty.clone()), len)),
                            None => self.c_type(&Type::List(Box::new(elem_ty.clone()))),
                        };
                        let idx_tmp = self.fresh_tmp("idx");
                        let elem_ct = self.c_type(&elem_ty);
                        self.emit_line(&format!("{} {} = {};", seq_ct, iter_tmp, iter_c));
                        let limit = match arr_len_opt {
                            Some(len) => format!("(int64_t){}", len),
                            None => format!("{}.len", iter_tmp),
                        };
                        self.emit_line(&format!(
                            "for (int64_t {} = 0; {} < {}; {}++) {{",
                            idx_tmp, idx_tmp, limit, idx_tmp
                        ));
                        self.indent += 1;
                        self.push_scope();
                        let loop_scope_idx = self.scopes.len() - 1;
                        self.loop_stack.push((loop_scope_idx, None));
                        self.emit_line(&format!(
                            "{} {} = {}.data[{}];",
                            elem_ct, var, iter_tmp, idx_tmp
                        ));
                        self.var_types.insert(var.clone(), elem_ty.clone());
                        for s in body {
                            self.emit_stmt(s);
                        }
                        self.loop_stack.pop();
                        self.pop_scope_and_cleanup();
                        self.indent -= 1;
                        self.emit_line("}");
                        if arr_len_opt.is_none() && !matches!(iter.kind, ExprKind::Ident(_)) {
                            let key = self.mangle(&elem_ty);
                            self.emit_line(&format!("el_list_{}_free(&{});", key, iter_tmp));
                        }
                    }
                }
            }
            Stmt::Break { .. } => {
                if let Some((loop_scope_idx, _)) = self.loop_stack.last().cloned() {
                    let frames: Vec<_> = self.scopes[loop_scope_idx..].iter().rev().cloned().collect();
                    for frame in frames {
                        self.emit_frame_cleanup(&frame);
                    }
                }
                self.emit_line("break;");
            }
            Stmt::Continue { .. } => {
                if let Some((loop_scope_idx, cont_lbl)) = self.loop_stack.last().cloned() {
                    let frames: Vec<_> = self.scopes[loop_scope_idx..].iter().rev().cloned().collect();
                    for frame in frames {
                        self.emit_frame_cleanup(&frame);
                    }
                    if let Some(lbl) = cont_lbl {
                        self.emit_line(&format!("goto {};", lbl));
                    } else {
                        self.emit_line("continue;");
                    }
                } else {
                    self.emit_line("continue;");
                }
            }
            Stmt::Return { value, .. } => {
                if let Some(expr) = value {
                    let ty = self.infer_expr_type(expr);
                    let ct = self.c_type(&ty);
                    let tmp = self.fresh_tmp("ret");
                    let val_c = self.emit_expr(expr, Some(&ty));
                    self.emit_line(&format!("{} {} = {};", ct, tmp, val_c));
                    self.zero_if_moved(expr, &ty);
                    self.emit_all_scopes_cleanup();
                    self.emit_line(&format!("return {};", tmp));
                } else {
                    self.emit_all_scopes_cleanup();
                    self.emit_line("return;");
                }
            }
            Stmt::Arena {
                name,
                size,
                body,
                span,
            } => {
                self.emit_line("{");
                self.indent += 1;
                self.push_scope();
                if let Some(sz_expr) = size {
                    let sz_c = self.emit_expr(sz_expr, Some(&Type::Int));
                    self.emit_line(&format!(
                        "el_arena* {} = el_arena_new_checked((int64_t)({}), {}, false);",
                        name, sz_c, span.line
                    ));
                } else {
                    self.emit_line(&format!(
                        "el_arena* {} = el_arena_new_checked(4096, {}, true);",
                        name, span.line
                    ));
                }
                self.var_types.insert(name.clone(), Type::Arena);
                self.scopes.last_mut().unwrap().arenas.push(name.clone());
                for s in body {
                    self.emit_stmt(s);
                }
                self.pop_scope_and_cleanup();
                self.indent -= 1;
                self.emit_line("}");
            }
            Stmt::Assert { cond, msg, span } => {
                let cc = self.emit_expr(cond, Some(&Type::Bool));
                self.emit_line(&format!("if (EL_UNLIKELY(!({}))) {{", cc));
                self.indent += 1;
                if let Some(mexpr) = msg {
                    let mc = self.emit_expr(mexpr, Some(&Type::Str));
                    let mtmp = self.fresh_tmp("amsg");
                    self.emit_line(&format!("el_str {} = {};", mtmp, mc));
                    self.emit_line(&format!(
                        "fprintf(stderr, \"ELang assertion failed at line {}: %.*s\\n\", (int){}.len, {}.data ? {}.data : \"\");",
                        span.line, mtmp, mtmp, mtmp
                    ));
                } else {
                    self.emit_line(&format!(
                        "fprintf(stderr, \"ELang assertion failed at line {}\\n\");",
                        span.line
                    ));
                }
                self.emit_line("exit(1);");
                self.indent -= 1;
                self.emit_line("}");
            }
            Stmt::Unsafe { body, .. } => {
                self.emit_line("{ /* unsafe */");
                self.indent += 1;
                self.push_scope();
                for s in body {
                    self.emit_stmt(s);
                }
                self.pop_scope_and_cleanup();
                self.indent -= 1;
                self.emit_line("}");
            }
            Stmt::Expr { expr, .. } => {
                let ty = self.infer_expr_type(expr);
                let val_c = self.emit_expr(expr, None);
                if ty == Type::Void {
                    self.emit_line(&format!("{};", val_c));
                } else if self.is_ty_owned(&ty) {
                    let tmp = self.fresh_tmp("discard");
                    let ct = self.c_type(&ty);
                    self.emit_line(&format!("{} {} = {};", ct, tmp, val_c));
                    self.emit_free_var(&tmp, &ty);
                } else {
                    self.emit_line(&format!("(void)({});", val_c));
                }
            }
        }
    }

    fn try_direct_map_iter<'b>(
        &self,
        iter: &'b Expr,
        val_var: Option<&str>,
        body: &[Stmt],
    ) -> Option<(&'b Expr, Type, Type, MapLoopBind)> {
        let iter_ty = self.infer_expr_type(iter);
        if let Type::Map(k_ty, v_ty) = iter_ty {
            let mode = if val_var.is_some() {
                MapLoopBind::KeyValue
            } else {
                MapLoopBind::Key
            };
            return Some((iter, *k_ty, *v_ty, mode));
        }
        if val_var.is_some() {
            return None;
        }
        if let ExprKind::MethodCall {
            object,
            method,
            args,
            ..
        } = &iter.kind
        {
            if args.is_empty() && (method == "keys" || method == "values") {
                if let Type::Map(k_ty, v_ty) = self.infer_expr_type(object) {
                    if let Some(root_name) = expr_root_name(object) {
                        if stmts_touch_var_mutably(body, root_name) {
                            return None;
                        }
                    }
                    let mode = if method == "keys" {
                        MapLoopBind::Key
                    } else {
                        MapLoopBind::Value
                    };
                    return Some((object, *k_ty, *v_ty, mode));
                }
            }
        }
        None
    }

    fn emit_map_direct_loop(
        &mut self,
        map_expr: &Expr,
        k_ty: &Type,
        v_ty: &Type,
        var: &str,
        val_var: Option<&str>,
        bind_mode: MapLoopBind,
        body: &[Stmt],
    ) {
        let map_ty = Type::Map(Box::new(k_ty.clone()), Box::new(v_ty.clone()));
        let map_ct = self.c_type(&map_ty);
        let map_c = self.emit_expr(map_expr, None);
        let mp_ptr = self.fresh_tmp("mp");
        let idx_tmp = self.fresh_tmp("mi");
        let stable_lvalue = is_stable_map_lvalue(map_expr);

        if !stable_lvalue {
            let tmp_val = self.fresh_tmp("mtmp");
            self.push_scope();
            self.emit_line(&format!("{} {} = {};", map_ct, tmp_val, map_c));
            self.scopes
                .last_mut()
                .unwrap()
                .owned_vars
                .push((tmp_val.clone(), map_ty));
            self.emit_line(&format!("const {}* {} = &{};", map_ct, mp_ptr, tmp_val));
        } else {
            self.emit_line(&format!("const {}* {} = &({});", map_ct, mp_ptr, map_c));
        }

        self.emit_line(&format!(
            "for (int64_t {} = 0; {} < {}->count; {}++) {{",
            idx_tmp, idx_tmp, mp_ptr, idx_tmp
        ));
        self.indent += 1;
        self.emit_line(&format!(
            "if (!{}->entries[{}].active) continue;",
            mp_ptr, idx_tmp
        ));
        self.push_scope();
        let loop_scope_idx = self.scopes.len() - 1;
        self.loop_stack.push((loop_scope_idx, None));

        match bind_mode {
            MapLoopBind::Key => {
                let kct = self.c_type(k_ty);
                self.emit_line(&format!(
                    "{} {} = {}->entries[{}].key;",
                    kct, var, mp_ptr, idx_tmp
                ));
                self.var_types.insert(var.to_string(), k_ty.clone());
            }
            MapLoopBind::Value => {
                let vct = self.c_type(v_ty);
                self.emit_line(&format!(
                    "{} {} = {}->entries[{}].val;",
                    vct, var, mp_ptr, idx_tmp
                ));
                self.var_types.insert(var.to_string(), v_ty.clone());
            }
            MapLoopBind::KeyValue => {
                let kct = self.c_type(k_ty);
                let vct = self.c_type(v_ty);
                self.emit_line(&format!(
                    "{} {} = {}->entries[{}].key;",
                    kct, var, mp_ptr, idx_tmp
                ));
                self.var_types.insert(var.to_string(), k_ty.clone());
                if let Some(vv) = val_var {
                    self.emit_line(&format!(
                        "{} {} = {}->entries[{}].val;",
                        vct, vv, mp_ptr, idx_tmp
                    ));
                    self.var_types.insert(vv.to_string(), v_ty.clone());
                }
            }
        }

        for s in body {
            self.emit_stmt(s);
        }
        self.loop_stack.pop();
        self.pop_scope_and_cleanup();
        self.indent -= 1;
        self.emit_line("}");

        if !stable_lvalue {
            self.pop_scope_and_cleanup();
        }
    }

    fn zero_if_moved(&mut self, expr: &Expr, ty: &Type) {
        if let ExprKind::Ident(name) = &expr.kind {
            if self.is_ty_owned(ty) {
                let ct = self.c_type(ty);
                let cn = c_ident(name);
                let target_c = if self.mut_params.contains(name) {
                    format!("(*{})", cn)
                } else {
                    cn
                };
                self.emit_line(&format!("{} = ({}){{0}};", target_c, ct));
            }
        }
    }

    fn emit_lvalue_expr(&mut self, expr: &Expr) -> String {
        match &expr.kind {
            ExprKind::Ident(name) => {
                if let Some((target_mod, fn_name)) = self
                    .current_src_module()
                    .fn_value_refs
                    .get(&(expr.span.line, expr.span.col))
                    .cloned()
                {
                    let sig = self.checked.modules[target_mod]
                        .functions
                        .get(&fn_name)
                        .unwrap()
                        .clone();
                    let ptypes: Vec<Type> =
                        sig.params.iter().map(|(_, _, t)| t.clone()).collect();
                    let fn_ty = Type::Fn {
                        params: ptypes,
                        ret: Box::new(sig.return_type.clone()),
                    };
                    let fn_c_struct = self.c_type(&fn_ty);
                    let wrap_name = self.ensure_fn_wrapper(target_mod, &fn_name, &sig);
                    return format!(
                        "(({}){{ .fn = {}, .env = NULL }})",
                        fn_c_struct, wrap_name
                    );
                }
                if let Some(lit) = self
                    .current_src_module()
                    .bare_map_keys
                    .get(&(expr.span.line, expr.span.col))
                {
                    let esc = escape_c_string(lit);
                    return format!("el_str_lit(\"{}\", {})", esc, lit.len());
                }
                let cn = c_ident(name);
                if self.mut_params.contains(name) {
                    format!("(*{})", cn)
                } else {
                    cn
                }
            }
            ExprKind::FieldAccess { object, field, .. } => {
                format!("{}.{}", self.emit_lvalue_expr(object), field)
            }
            _ => self.emit_expr(expr, None),
        }
    }

    fn emit_expr(&mut self, expr: &Expr, expected: Option<&Type>) -> String {
        match &expr.kind {
            ExprKind::Int(v) => {
                let ty = expected
                    .filter(|t| t.is_integer())
                    .cloned()
                    .unwrap_or_else(|| self.infer_expr_type(expr));
                match ty {
                    Type::I8 => format!("((int8_t){})", v),
                    Type::I16 => format!("((int16_t){})", v),
                    Type::I32 => format!("((int32_t){})", v),
                    Type::U8 => format!("((uint8_t){})", v),
                    Type::U16 => format!("((uint16_t){})", v),
                    Type::U32 => format!("((uint32_t){})", v),
                    Type::U64 => format!("((uint64_t){})", v),
                    _ => format!("((int64_t){})", v),
                }
            }
            ExprKind::Float(v) => {
                let ty = expected
                    .filter(|t| t.is_float())
                    .cloned()
                    .unwrap_or_else(|| self.infer_expr_type(expr));
                let s = format!("{}", v);
                let num = if s.contains('.') || s.contains('e') || s.contains('E') {
                    s
                } else {
                    format!("{}.0", s)
                };
                if ty == Type::F32 {
                    format!("((float){}f)", num)
                } else {
                    num
                }
            }
            ExprKind::Str(s) => {
                let esc = escape_c_string(s);
                format!("el_str_lit(\"{}\", {})", esc, s.len())
            }
            ExprKind::Bool(b) => {
                if *b {
                    "true".into()
                } else {
                    "false".into()
                }
            }
            ExprKind::Ident(name) => {
                if let Some((target_mod, fn_name)) = self
                    .current_src_module()
                    .fn_value_refs
                    .get(&(expr.span.line, expr.span.col))
                    .cloned()
                {
                    let sig = self.checked.modules[target_mod]
                        .functions
                        .get(&fn_name)
                        .unwrap()
                        .clone();
                    let ptypes: Vec<Type> =
                        sig.params.iter().map(|(_, _, t)| t.clone()).collect();
                    let fn_ty = Type::Fn {
                        params: ptypes,
                        ret: Box::new(sig.return_type.clone()),
                    };
                    let fn_c_struct = self.c_type(&fn_ty);
                    let wrap_name = self.ensure_fn_wrapper(target_mod, &fn_name, &sig);
                    return format!(
                        "(({}){{ .fn = {}, .env = NULL }})",
                        fn_c_struct, wrap_name
                    );
                }
                if let Some(lit) = self
                    .current_src_module()
                    .bare_map_keys
                    .get(&(expr.span.line, expr.span.col))
                {
                    let esc = escape_c_string(lit);
                    return format!("el_str_lit(\"{}\", {})", esc, lit.len());
                }
                let cn = c_ident(name);
                if self.mut_params.contains(name) {
                    format!("(*{})", cn)
                } else {
                    cn
                }
            }
            ExprKind::List(items) => {
                let seq_ty = expected
                    .cloned()
                    .unwrap_or_else(|| self.infer_expr_type(expr));
                if let Type::Array(inner, len) = seq_ty {
                    let key = format!("{}_{}", len, self.mangle(&inner));
                    let aname = format!("el_arr_{}", key);
                    self.register_array_type(&inner, len);
                    let tmp = self.fresh_tmp("arr");
                    self.emit_line(&format!("{} {} = {{0}};", aname, tmp));
                    for (idx, item) in items.iter().enumerate() {
                        let ic = self.emit_expr(item, Some(&inner));
                        self.emit_line(&format!("{}.data[{}] = {};", tmp, idx, ic));
                        self.zero_if_moved(item, &inner);
                    }
                    return tmp;
                }
                let inner = match &seq_ty {
                    Type::List(t) => t.as_ref().clone(),
                    _ => Type::Int,
                };
                let key = self.mangle(&inner);
                let lname = format!("el_list_{}", key);
                self.register_list_type(&inner);
                let tmp = self.fresh_tmp("list");
                self.emit_line(&format!("{} {} = {{0}};", lname, tmp));
                for item in items {
                    let ic = self.emit_expr(item, Some(&inner));
                    self.emit_line(&format!("{}_push(&{}, {});", lname, tmp, ic));
                    self.zero_if_moved(item, &inner);
                }
                tmp
            }
            ExprKind::Map(entries) => {
                let map_ty = expected
                    .cloned()
                    .unwrap_or_else(|| self.infer_expr_type(expr));
                let (k_ty, v_ty) = match &map_ty {
                    Type::Map(k, v) => (k.as_ref().clone(), v.as_ref().clone()),
                    _ => (Type::Str, Type::Int),
                };
                self.register_map_type(&k_ty, &v_ty);
                let kv = format!("{}_{}", self.mangle(&k_ty), self.mangle(&v_ty));
                let mname = format!("el_map_{}", kv);
                let tmp = self.fresh_tmp("map");
                self.emit_line(&format!("{} {} = {{0}};", mname, tmp));
                for (kexpr, vexpr) in entries {
                    let kc = self.emit_expr(kexpr, Some(&k_ty));
                    let vc = self.emit_expr(vexpr, Some(&v_ty));
                    if k_ty == Type::Str && is_temp_owned_str(kexpr) {
                        let ktmp = self.fresh_tmp("mkey");
                        self.emit_line(&format!("el_str {} = {};", ktmp, kc));
                        self.emit_line(&format!("{}_set(&{}, {}, {});", mname, tmp, ktmp, vc));
                        self.emit_line(&format!("el_str_free(&{});", ktmp));
                    } else {
                        self.emit_line(&format!("{}_set(&{}, {}, {});", mname, tmp, kc, vc));
                    }
                    self.zero_if_moved(vexpr, &v_ty);
                }
                tmp
            }
            ExprKind::Unary { op, expr: inner } => {
                let ty = self.infer_expr_type(expr);
                let ic = self.emit_expr(inner, Some(&ty));
                match op {
                    UnOp::Neg => {
                        if !self.opts.release_unsafe {
                            match ty {
                                Type::Int => format!("el_neg_i64({}, {})", ic, expr.span.line),
                                Type::I8 => format!("el_neg_i8({}, {})", ic, expr.span.line),
                                Type::I16 => format!("el_neg_i16({}, {})", ic, expr.span.line),
                                Type::I32 => format!("el_neg_i32({}, {})", ic, expr.span.line),
                                _ => format!("(-({}))", ic),
                            }
                        } else {
                            format!("(-({}))", ic)
                        }
                    }
                    UnOp::Not => format!("(!({}))", ic),
                    UnOp::BitNot => {
                        let ct = self.c_type(&ty);
                        format!("(({})(~({})))", ct, ic)
                    }
                }
            }
            ExprKind::Binary { op, left, right } => self.emit_binary(*op, left, right, expr.span),
            ExprKind::Call { callee, args, .. } => self.emit_call(expr, callee, args, expected),
            ExprKind::CallExpr { callee, args } => self.emit_call_expr(callee, args),
            ExprKind::Lambda {
                params,
                body,
                is_expr_body,
                span,
            } => self.emit_lambda(params, body, *is_expr_body, *span),
            ExprKind::MethodCall {
                object,
                method,
                args,
                ..
            } => self.emit_method_call(expr, object, method, args),
            ExprKind::StructLit { name, fields, .. } => {
                if let Some((tmod, sname)) = self
                    .current_src_module()
                    .struct_lit_targets
                    .get(&(expr.span.line, expr.span.col))
                    .cloned()
                {
                    self.emit_struct_lit(tmod, &sname, fields)
                } else {
                    self.emit_struct_lit(self.active_src_module, name, fields)
                }
            }
            ExprKind::ModuleStructLit {
                module,
                name,
                fields,
                ..
            } => {
                if let Some((tmod, sname)) = self
                    .current_src_module()
                    .struct_lit_targets
                    .get(&(expr.span.line, expr.span.col))
                    .cloned()
                {
                    self.emit_struct_lit(tmod, &sname, fields)
                } else {
                    let target_idx = self.current_src_module().imports[module];
                    self.emit_struct_lit(target_idx, name, fields)
                }
            }
            ExprKind::GenericRef { .. } => "0".into(),
            ExprKind::FieldAccess { object, field, .. } => {
                if let Some((emod, ename, variant)) = self
                    .current_src_module()
                    .enum_variants
                    .get(&(expr.span.line, expr.span.col))
                    .cloned()
                {
                    let cname = self.enum_c_name(emod, &ename);
                    return format!("(({}){{ .tag = {}_{} }})", cname, cname, variant);
                }
                let oc = self.emit_expr(object, None);
                format!("(({}).{})", oc, field)
            }
            ExprKind::Index { object, index } => {
                let obj_ty = self.infer_expr_type(object);
                let oc = self.emit_expr(object, None);
                match obj_ty {
                    Type::List(inner) => {
                        let ic = self.emit_expr(index, Some(&Type::Int));
                        let key = self.mangle(&inner);
                        format!("el_list_{}_get(&{}, {}, {})", key, oc, ic, expr.span.line)
                    }
                    Type::Array(inner, len) => {
                        let ic = self.emit_expr(index, Some(&Type::Int));
                        if self.opts.release_unsafe {
                            format!("(({}).data[{}])", oc, ic)
                        } else {
                            let key = format!("{}_{}", len, self.mangle(&inner));
                            format!("el_arr_{}_get(&{}, {}, {})", key, oc, ic, expr.span.line)
                        }
                    }
                    Type::Bytes => {
                        let ic = self.emit_expr(index, Some(&Type::Int));
                        if self.opts.release_unsafe {
                            format!("(({}).data[{}])", oc, ic)
                        } else {
                            format!("el_bytes_get(&{}, {}, {})", oc, ic, expr.span.line)
                        }
                    }
                    Type::Str => {
                        let ic = self.emit_expr(index, Some(&Type::Int));
                        format!("el_str_get(&{}, {}, {})", oc, ic, expr.span.line)
                    }
                    Type::Map(k_ty, v_ty) => {
                        let kc = self.emit_expr(index, Some(&k_ty));
                        let kv = format!("{}_{}", self.mangle(&k_ty), self.mangle(&v_ty));
                        if *k_ty == Type::Str && is_temp_owned_str(index) {
                            let ktmp = self.fresh_tmp("mkey");
                            let vtmp = self.fresh_tmp("mval");
                            let vct = self.c_type(&v_ty);
                            self.emit_line(&format!("el_str {} = {};", ktmp, kc));
                            self.emit_line(&format!(
                                "{} {} = el_map_{}_get(&{}, {}, {});",
                                vct, vtmp, kv, oc, ktmp, expr.span.line
                            ));
                            self.emit_line(&format!("el_str_free(&{});", ktmp));
                            vtmp
                        } else {
                            format!("el_map_{}_get(&{}, {}, {})", kv, oc, kc, expr.span.line)
                        }
                    }
                    Type::Ptr(_) => {
                        let ic = self.emit_expr(index, Some(&Type::Int));
                        format!("(({})[{}])", oc, ic)
                    }
                    _ => "0".into(),
                }
            }
            ExprKind::Cast { expr: inner, .. } => {
                let from_ty = self.infer_expr_type(inner);
                let to_ty = self.infer_expr_type(expr);
                let ct = self.c_type(&to_ty);
                let ic = self.emit_expr(inner, None);
                match (&from_ty, &to_ty) {
                    (t, Type::Ptr(_)) if t.is_integer() => {
                        format!("(({})(uintptr_t)({}))", ct, ic)
                    }
                    (Type::Ptr(_), t) if t.is_integer() => {
                        format!("(({})(uintptr_t)({}))", ct, ic)
                    }
                    _ => format!("(({})({}))", ct, ic),
                }
            }
            ExprKind::Ok(inner) => {
                let res_ty = expected
                    .cloned()
                    .unwrap_or_else(|| self.infer_expr_type(expr));
                let inner_ty = match &res_ty {
                    Type::Result(t) => t.as_ref().clone(),
                    _ => self.infer_expr_type(inner),
                };
                let key = self.mangle(&inner_ty);
                self.register_result_type(&inner_ty);
                let vc = self.emit_expr(inner, Some(&inner_ty));
                let tmp = self.fresh_tmp("ok");
                self.emit_line(&format!(
                    "el_res_{} {} = {{ .ok = true, .value = {}, .err = {{0}} }};",
                    key, tmp, vc
                ));
                self.zero_if_moved(inner, &inner_ty);
                tmp
            }
            ExprKind::Err(inner) => {
                let res_ty = expected
                    .cloned()
                    .unwrap_or_else(|| self.infer_expr_type(expr));
                let inner_ty = match &res_ty {
                    Type::Result(t) => t.as_ref().clone(),
                    _ => Type::Int,
                };
                let key = self.mangle(&inner_ty);
                self.register_result_type(&inner_ty);
                let msg_c = self.emit_expr(inner, Some(&Type::Str));
                let tmp = self.fresh_tmp("err");
                self.emit_line(&format!(
                    "el_res_{} {} = {{ .ok = false, .value = {{0}}, .err = {} }};",
                    key, tmp, msg_c
                ));
                self.zero_if_moved(inner, &Type::Str);
                tmp
            }
            ExprKind::Try(inner) => self.emit_try(expr, inner),
            ExprKind::Await(inner) => self.emit_await(expr, inner),
            ExprKind::Spawn { args, .. } => self.emit_spawn(expr, args),
            ExprKind::Range { .. } => "0".into(),
        }
    }

    fn emit_binary(
        &mut self,
        op: BinOp,
        left: &Expr,
        right: &Expr,
        span: crate::token::Span,
    ) -> String {
        if op == BinOp::Add && self.infer_expr_type(left) == Type::Str {
            return self.emit_str_add_chain(left, right);
        }
        if matches!(left.kind, ExprKind::Binary { .. }) {
            let mut chain: Vec<(BinOp, &Expr, crate::token::Span)> = vec![(op, right, span)];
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
            let mut lt = self.infer_expr_type(cur);
            let mut lc = self.emit_expr(cur, Some(&lt));
            for (cop, r_expr, cspan) in chain.into_iter().rev() {
                if (matches!(cur.kind, ExprKind::Int(_)) && !matches!(r_expr.kind, ExprKind::Int(_)))
                    || (matches!(cur.kind, ExprKind::Float(_))
                        && !matches!(r_expr.kind, ExprKind::Float(_)))
                {
                    let rt = self.infer_expr_type(r_expr);
                    if rt != lt {
                        lt = rt;
                        lc = self.emit_expr(cur, Some(&lt));
                    }
                }
                let rc = self.emit_expr(r_expr, Some(&lt));
                lc = self.format_binary_c(cop, &lt, &lc, r_expr, &rc, cspan);
                if let Some(nt) = self
                    .current_src_module()
                    .expr_types
                    .get(&(cspan.line, cspan.col))
                {
                    lt = nt.clone();
                }
            }
            return lc;
        }
        let lt = if (matches!(left.kind, ExprKind::Int(_))
            && !matches!(right.kind, ExprKind::Int(_)))
            || (matches!(left.kind, ExprKind::Float(_))
                && !matches!(right.kind, ExprKind::Float(_)))
        {
            self.infer_expr_type(right)
        } else {
            self.infer_expr_type(left)
        };
        let lc = self.emit_expr(left, Some(&lt));
        let rc = self.emit_expr(right, Some(&lt));
        self.format_binary_c(op, &lt, &lc, right, &rc, span)
    }

    fn collect_str_add_parts<'b>(&self, expr: &'b Expr, out: &mut Vec<&'b Expr>) {
        if let ExprKind::Binary {
            op: BinOp::Add,
            left,
            right,
        } = &expr.kind
        {
            if self.infer_expr_type(left) == Type::Str {
                self.collect_str_add_parts(left, out);
                self.collect_str_add_parts(right, out);
                return;
            }
        }
        out.push(expr);
    }

    fn emit_str_add_chain(&mut self, left: &Expr, right: &Expr) -> String {
        let mut raw_parts: Vec<&Expr> = Vec::new();
        self.collect_str_add_parts(left, &mut raw_parts);
        self.collect_str_add_parts(right, &mut raw_parts);

        enum StrPart {
            Lit(String),
            IntBuf { buf_var: String, len_var: String },
            StrVar { var: String, needs_free: bool },
        }

        let mut parts: Vec<StrPart> = Vec::with_capacity(raw_parts.len());
        for part in raw_parts {
            match &part.kind {
                ExprKind::Str(lit) => {
                    if lit.is_empty() {
                        continue;
                    }
                    if let Some(StrPart::Lit(prev)) = parts.last_mut() {
                        prev.push_str(lit);
                    } else {
                        parts.push(StrPart::Lit(lit.clone()));
                    }
                }
                ExprKind::MethodCall {
                    object,
                    method,
                    args,
                    ..
                } if method == "to_str" && args.is_empty() && self.infer_expr_type(object).is_integer() => {
                    let obj_ty = self.infer_expr_type(object);
                    let vc = self.emit_expr(object, Some(&obj_ty));
                    let buf_var = self.fresh_tmp("ibuf");
                    let len_var = self.fresh_tmp("ilen");
                    self.emit_line(&format!("char {}[24];", buf_var));
                    let fmt_call = match obj_ty {
                        Type::U8 | Type::U16 | Type::U32 | Type::U64 => {
                            format!("el_fmt_u64((uint64_t)({}), {})", vc, buf_var)
                        }
                        _ => format!("el_fmt_i64((int64_t)({}), {})", vc, buf_var),
                    };
                    self.emit_line(&format!("int64_t {} = {};", len_var, fmt_call));
                    parts.push(StrPart::IntBuf { buf_var, len_var });
                }
                _ => {
                    let pc = self.emit_expr(part, Some(&Type::Str));
                    let pvar = self.fresh_tmp("sp");
                    self.emit_line(&format!("el_str {} = {};", pvar, pc));
                    parts.push(StrPart::StrVar {
                        var: pvar,
                        needs_free: is_temp_owned_str(part),
                    });
                }
            }
        }

        if parts.is_empty() {
            return "el_str_lit(\"\", 0)".into();
        }
        if parts.len() == 1 {
            if let StrPart::Lit(s) = &parts[0] {
                let esc = escape_c_string(s);
                return format!("el_str_lit(\"{}\", {})", esc, s.len());
            }
        }

        let mut len_terms: Vec<String> = Vec::with_capacity(parts.len());
        for p in &parts {
            match p {
                StrPart::Lit(s) => len_terms.push(format!("(int64_t){}", s.len())),
                StrPart::IntBuf { len_var, .. } => len_terms.push(len_var.clone()),
                StrPart::StrVar { var, .. } => len_terms.push(format!("{}.len", var)),
            }
        }
        let total_var = self.fresh_tmp("slen");
        let buf_var = self.fresh_tmp("sbuf");
        let wp_var = self.fresh_tmp("swp");
        let res_var = self.fresh_tmp("sres");

        self.emit_line(&format!("int64_t {} = {};", total_var, len_terms.join(" + ")));
        self.emit_line(&format!(
            "char* {} = (char*)malloc((size_t){} + 1);",
            buf_var, total_var
        ));
        self.emit_line(&format!(
            "if (!{}) {{ fprintf(stderr, \"ELang runtime error: out of memory\\n\"); exit(1); }}",
            buf_var
        ));
        self.emit_line(&format!("char* {} = {};", wp_var, buf_var));
        for p in &parts {
            match p {
                StrPart::Lit(s) => {
                    let esc = escape_c_string(s);
                    self.emit_line(&format!(
                        "memcpy({}, \"{}\", (size_t){}); {} += {};",
                        wp_var, esc, s.len(), wp_var, s.len()
                    ));
                }
                StrPart::IntBuf { buf_var: ib, len_var: il } => {
                    self.emit_line(&format!(
                        "memcpy({}, {}, (size_t){}); {} += {};",
                        wp_var, ib, il, wp_var, il
                    ));
                }
                StrPart::StrVar { var, needs_free } => {
                    self.emit_line(&format!(
                        "if ({}.len > 0) {{ memcpy({}, {}.data, (size_t){}.len); {} += {}.len; }}",
                        var, wp_var, var, var, wp_var, var
                    ));
                    if *needs_free {
                        self.emit_line(&format!("el_str_free(&{});", var));
                    }
                }
            }
        }
        self.emit_line(&format!("*{} = '\\0';", wp_var));
        self.emit_line(&format!(
            "el_str {} = {{ .data = {}, .len = {}, .owned = true }};",
            res_var, buf_var, total_var
        ));
        res_var
    }

    fn format_binary_c(
        &mut self,
        op: BinOp,
        lt: &Type,
        lc: &str,
        right: &Expr,
        rc: &str,
        span: crate::token::Span,
    ) -> String {
        if *lt == Type::Str {
            match op {
                BinOp::Add => return format!("el_str_concat({}, {})", lc, rc),
                BinOp::Eq => return format!("el_str_eq({}, {})", lc, rc),
                BinOp::NotEq => return format!("(!el_str_eq({}, {}))", lc, rc),
                _ => {}
            }
        }
        if let Type::Enum { module_idx, name } = lt {
            let cname = self.enum_c_name(*module_idx, name);
            match op {
                BinOp::Eq => return format!("el_enum_{}_eq({}, {})", cname, lc, rc),
                BinOp::NotEq => return format!("(!el_enum_{}_eq({}, {}))", cname, lc, rc),
                _ => {}
            }
        }
        let is_var_divisor = !matches!(right.kind, ExprKind::Int(_));
        if lt.is_integer() {
            let suffix = match lt {
                Type::Int => "i64",
                Type::I8 => "i8",
                Type::I16 => "i16",
                Type::I32 => "i32",
                Type::U8 => "u8",
                Type::U16 => "u16",
                Type::U32 => "u32",
                Type::U64 => "u64",
                _ => "i64",
            };
            if !self.opts.release_unsafe {
                match op {
                    BinOp::Add => return format!("el_add_{}({}, {}, {})", suffix, lc, rc, span.line),
                    BinOp::Sub => return format!("el_sub_{}({}, {}, {})", suffix, lc, rc, span.line),
                    BinOp::Mul => return format!("el_mul_{}({}, {}, {})", suffix, lc, rc, span.line),
                    BinOp::Div => {
                        if *lt == Type::Int && is_var_divisor {
                            return format!("el_div_i64_var({}, {}, {})", lc, rc, span.line);
                        }
                        return format!("el_div_{}({}, {}, {})", suffix, lc, rc, span.line);
                    }
                    BinOp::Mod => {
                        if *lt == Type::Int && is_var_divisor {
                            return format!("el_mod_i64_var({}, {}, {})", lc, rc, span.line);
                        }
                        return format!("el_mod_{}({}, {}, {})", suffix, lc, rc, span.line);
                    }
                    BinOp::Shl => return format!("el_shl_{}({}, {}, {})", suffix, lc, rc, span.line),
                    BinOp::Shr => return format!("el_shr_{}({}, {}, {})", suffix, lc, rc, span.line),
                    _ => {}
                }
            } else if op == BinOp::Shl {
                let (ct, ut) = match lt {
                    Type::Int => ("int64_t", "uint64_t"),
                    Type::I8 => ("int8_t", "uint8_t"),
                    Type::I16 => ("int16_t", "uint16_t"),
                    Type::I32 => ("int32_t", "uint32_t"),
                    Type::U8 => ("uint8_t", "uint8_t"),
                    Type::U16 => ("uint16_t", "uint16_t"),
                    Type::U32 => ("uint32_t", "uint32_t"),
                    Type::U64 => ("uint64_t", "uint64_t"),
                    _ => ("int64_t", "uint64_t"),
                };
                return format!("(({})(({})(({}) ) << ({})))", ct, ut, lc, rc);
            }
        }
        if self.opts.release_unsafe && *lt == Type::Int && is_var_divisor {
            match op {
                BinOp::Div => return format!("el_div_i64_fast({}, {})", lc, rc),
                BinOp::Mod => return format!("el_mod_i64_fast({}, {})", lc, rc),
                _ => {}
            }
        }
        if matches!(op, BinOp::BitAnd | BinOp::BitOr | BinOp::BitXor) {
            let ct = self.c_type(lt);
            let cop = match op {
                BinOp::BitAnd => "&",
                BinOp::BitOr => "|",
                BinOp::BitXor => "^",
                _ => "&",
            };
            return format!("(({})(({}) {} ({})))", ct, lc, cop, rc);
        }
        let cop = match op {
            BinOp::Add => "+",
            BinOp::Sub => "-",
            BinOp::Mul => "*",
            BinOp::Div => "/",
            BinOp::Mod => "%",
            BinOp::BitAnd => "&",
            BinOp::BitOr => "|",
            BinOp::BitXor => "^",
            BinOp::Shl => "<<",
            BinOp::Shr => ">>",
            BinOp::Eq => "==",
            BinOp::NotEq => "!=",
            BinOp::Lt => "<",
            BinOp::LtEq => "<=",
            BinOp::Gt => ">",
            BinOp::GtEq => ">=",
            BinOp::And => "&&",
            BinOp::Or => "||",
        };
        format!("(({}) {} ({}))", lc, cop, rc)
    }

    fn emit_ask(&mut self, expr: &Expr, args: &[Expr], expected: Option<&Type>) -> String {
        let out_ty = expected
            .filter(|t| {
                **t == Type::Str
                    || t.is_numeric()
                    || matches!(t, Type::Result(inner) if **inner == Type::Str || inner.is_numeric())
            })
            .cloned()
            .unwrap_or_else(|| self.infer_expr_type(expr));
        let has_prompt = if args.len() == 1 { "true" } else { "false" };
        let prompt_c = if args.len() == 1 {
            self.emit_expr(&args[0], Some(&Type::Str))
        } else {
            "el_str_lit(\"\", 0)".into()
        };
        let line = expr.span.line;
        match &out_ty {
            Type::Str => format!("el_ask_str({}, {}, {})", has_prompt, prompt_c, line),
            Type::Int => format!("el_ask_i64({}, {}, {})", has_prompt, prompt_c, line),
            Type::I8 => format!("el_ask_i8({}, {}, {})", has_prompt, prompt_c, line),
            Type::I16 => format!("el_ask_i16({}, {}, {})", has_prompt, prompt_c, line),
            Type::I32 => format!("el_ask_i32({}, {}, {})", has_prompt, prompt_c, line),
            Type::U8 => format!("el_ask_u8({}, {}, {})", has_prompt, prompt_c, line),
            Type::U16 => format!("el_ask_u16({}, {}, {})", has_prompt, prompt_c, line),
            Type::U32 => format!("el_ask_u32({}, {}, {})", has_prompt, prompt_c, line),
            Type::U64 => format!("el_ask_u64({}, {}, {})", has_prompt, prompt_c, line),
            Type::F32 => format!("el_ask_f32({}, {}, {})", has_prompt, prompt_c, line),
            Type::F64 => format!("el_ask_f64({}, {}, {})", has_prompt, prompt_c, line),
            Type::Result(inner) if **inner == Type::Str => {
                format!("el_read_line_raw({}, {})", has_prompt, prompt_c)
            }
            Type::Result(inner) => {
                let key = self.mangle(inner);
                self.register_result_type(inner);
                let tmp_line = self.fresh_tmp("ask_line");
                let tmp_res = self.fresh_tmp("ask_res");
                self.emit_line(&format!(
                    "el_res_str {} = el_read_line_raw({}, {});",
                    tmp_line, has_prompt, prompt_c
                ));
                self.emit_line(&format!("el_res_{} {} = {{0}};", key, tmp_res));
                self.emit_line(&format!("if (!{}.ok) {{", tmp_line));
                self.emit_line(&format!(
                    "    {}.ok = false; {}.err = {}.err;",
                    tmp_res, tmp_res, tmp_line
                ));
                self.emit_line("} else {");
                match inner.as_ref() {
                    Type::Int => {
                        self.emit_line(&format!(
                            "    int64_t v = 0; bool ok = el_parse_i64({}.value, &v);",
                            tmp_line
                        ));
                    }
                    Type::I8 => {
                        self.emit_line(&format!(
                            "    int64_t v64 = 0; bool ok = el_parse_i64({}.value, &v64) && v64 >= INT8_MIN && v64 <= INT8_MAX; int8_t v = (int8_t)v64;",
                            tmp_line
                        ));
                    }
                    Type::I16 => {
                        self.emit_line(&format!(
                            "    int64_t v64 = 0; bool ok = el_parse_i64({}.value, &v64) && v64 >= INT16_MIN && v64 <= INT16_MAX; int16_t v = (int16_t)v64;",
                            tmp_line
                        ));
                    }
                    Type::I32 => {
                        self.emit_line(&format!(
                            "    int64_t v64 = 0; bool ok = el_parse_i64({}.value, &v64) && v64 >= INT32_MIN && v64 <= INT32_MAX; int32_t v = (int32_t)v64;",
                            tmp_line
                        ));
                    }
                    Type::U8 => {
                        self.emit_line(&format!(
                            "    uint64_t v64 = 0; bool ok = el_parse_u64({}.value, &v64) && v64 <= UINT8_MAX; uint8_t v = (uint8_t)v64;",
                            tmp_line
                        ));
                    }
                    Type::U16 => {
                        self.emit_line(&format!(
                            "    uint64_t v64 = 0; bool ok = el_parse_u64({}.value, &v64) && v64 <= UINT16_MAX; uint16_t v = (uint16_t)v64;",
                            tmp_line
                        ));
                    }
                    Type::U32 => {
                        self.emit_line(&format!(
                            "    uint64_t v64 = 0; bool ok = el_parse_u64({}.value, &v64) && v64 <= UINT32_MAX; uint32_t v = (uint32_t)v64;",
                            tmp_line
                        ));
                    }
                    Type::U64 => {
                        self.emit_line(&format!(
                            "    uint64_t v = 0; bool ok = el_parse_u64({}.value, &v);",
                            tmp_line
                        ));
                    }
                    Type::F32 => {
                        self.emit_line(&format!(
                            "    double v64 = 0.0; bool ok = el_parse_f64({}.value, &v64); float v = (float)v64;",
                            tmp_line
                        ));
                    }
                    Type::F64 => {
                        self.emit_line(&format!(
                            "    double v = 0.0; bool ok = el_parse_f64({}.value, &v);",
                            tmp_line
                        ));
                    }
                    _ => {
                        self.emit_line("    int64_t v = 0; bool ok = false;");
                    }
                }
                self.emit_line(&format!("    el_str_free(&{}.value);", tmp_line));
                self.emit_line(&format!(
                    "    if (ok) {{ {}.ok = true; {}.value = v; }}",
                    tmp_res, tmp_res
                ));
                self.emit_line(&format!(
                    "    else {{ {}.ok = false; {}.err = el_str_lit(\"invalid number\", 14); }}",
                    tmp_res, tmp_res
                ));
                self.emit_line("}");
                tmp_res
            }
            _ => "0".into(),
        }
    }

    fn emit_call(
        &mut self,
        expr: &Expr,
        callee: &str,
        args: &[Expr],
        expected: Option<&Type>,
    ) -> String {
        if let Some(Type::Fn { params, ret }) = self.var_types.get(callee).cloned() {
            let cn = c_ident(callee);
            let callee_c = if self.mut_params.contains(callee) {
                format!("(*{})", cn)
            } else {
                cn
            };
            return self.emit_fn_value_call(&callee_c, false, &params, &ret, args);
        }
        if callee == "ask" {
            return self.emit_ask(expr, args, expected);
        }
        if callee == "Mutex" || callee == "RwLock" {
            let sync_ty = self.infer_expr_type(expr);
            let (is_rw, inner) = match &sync_ty {
                Type::Mutex(i) => (false, (**i).clone()),
                Type::RwLock(i) => (true, (**i).clone()),
                _ => (false, Type::Int),
            };
            let key = self.mangle(&inner);
            if is_rw {
                self.register_rwlock_type(&inner);
            } else {
                self.register_mutex_type(&inner);
            }
            let vc = self.emit_expr(&args[0], Some(&inner));
            let prefix = if is_rw { "el_rwlock" } else { "el_mutex" };
            let tmp = self.fresh_tmp(if is_rw { "rw" } else { "mtx" });
            let sct = self.c_type(&sync_ty);
            self.emit_line(&format!("{} {} = {}_{}_new({});", sct, tmp, prefix, key, vc));
            self.zero_if_moved(&args[0], &inner);
            return tmp;
        }
        if callee == "Chan" {
            let chan_ty = self.infer_expr_type(expr);
            let key = match &chan_ty {
                Type::Chan(inner) => {
                    self.register_chan_type(inner);
                    self.mangle(inner)
                }
                _ => "int".into(),
            };
            let cap_c = if let Some(cap_arg) = args.first() {
                self.emit_expr(cap_arg, Some(&Type::Int))
            } else {
                "((int64_t)0)".into()
            };
            return format!("el_chan_{}_new({})", key, cap_c);
        }
        if callee == "null_ptr" {
            let ptr_ty = expected
                .cloned()
                .unwrap_or_else(|| self.infer_expr_type(expr));
            let ct = self.c_type(&ptr_ty);
            return format!("(({})NULL)", ct);
        }
        if callee == "ptr_of" {
            return self.emit_addr_of(&args[0]);
        }
        if args.is_empty()
            && self
                .checked
                .all_structs
                .contains_key(&(self.active_src_module, callee.to_string()))
        {
            return format!(
                "(({}){{0}})",
                self.struct_c_name(self.active_src_module, callee)
            );
        }
        if callee == "read_file" {
            let ac = self.emit_expr(&args[0], Some(&Type::Str));
            return format!("el_read_file({})", ac);
        }
        if callee == "write_file" {
            let a0 = self.emit_expr(&args[0], Some(&Type::Str));
            let a1 = self.emit_expr(&args[1], Some(&Type::Str));
            return format!("el_write_file({}, {})", a0, a1);
        }
        if callee == "args" {
            self.register_list_type(&Type::Str);
            return "el_args()".into();
        }
        if callee == "env" {
            let a0 = self.emit_expr(&args[0], Some(&Type::Str));
            return format!("el_env({})", a0);
        }
        if callee == "exit" {
            let a0 = self.emit_expr(&args[0], Some(&Type::Int));
            return format!("el_exit({})", a0);
        }
        if callee == "abs" {
            let xt = self.infer_expr_type(&args[0]);
            let ac = self.emit_expr(&args[0], Some(&xt));
            return match xt {
                Type::Int => {
                    if self.opts.release_unsafe {
                        format!("el_abs_i64_fast({})", ac)
                    } else {
                        format!("el_abs_i64({}, {})", ac, expr.span.line)
                    }
                }
                Type::F32 => format!("fabsf({})", ac),
                Type::F64 => format!("fabs({})", ac),
                _ => {
                    let ct = self.c_type(&xt);
                    format!("(({})(({} < 0) ? -({}){} : {}))", ct, ac, ac, "", ac)
                }
            };
        }
        if callee == "min" || callee == "max" {
            let lt = self.infer_expr_type(&args[0]);
            let a0 = self.emit_expr(&args[0], Some(&lt));
            let a1 = self.emit_expr(&args[1], Some(&lt));
            let ct = self.c_type(&lt);
            let t0 = self.fresh_tmp("mm0");
            let t1 = self.fresh_tmp("mm1");
            self.emit_line(&format!("{} {} = {}; {} {} = {};", ct, t0, a0, ct, t1, a1));
            let cmp = if callee == "min" { "<" } else { ">" };
            return format!("(({} {} {}) ? {} : {})", t0, cmp, t1, t0, t1);
        }
        if matches!(callee, "sqrt" | "floor" | "ceil" | "round") {
            let a0 = self.emit_expr(&args[0], Some(&Type::F64));
            return format!("{}({})", callee, a0);
        }
        if callee == "pow" {
            let a0 = self.emit_expr(&args[0], Some(&Type::F64));
            let a1 = self.emit_expr(&args[1], Some(&Type::F64));
            return format!("pow({}, {})", a0, a1);
        }
        if callee == "sleep_ms" {
            let a0 = self.emit_expr(&args[0], Some(&Type::Int));
            return format!("el_sleep_ms({})", a0);
        }
        if callee == "tcp_listen" {
            let a0 = self.emit_expr(&args[0], Some(&Type::Str));
            let a1 = self.emit_expr(&args[1], Some(&Type::Int));
            return format!("el_tcp_listen({}, {})", a0, a1);
        }
        if callee == "tcp_local_port" {
            let a0 = self.emit_expr(&args[0], Some(&Type::Int));
            return format!("el_tcp_local_port({})", a0);
        }
        if callee == "tcp_accept" {
            let a0 = self.emit_expr(&args[0], Some(&Type::Int));
            return format!("el_tcp_accept({})", a0);
        }
        if callee == "tcp_connect" {
            let a0 = self.emit_expr(&args[0], Some(&Type::Str));
            let a1 = self.emit_expr(&args[1], Some(&Type::Int));
            return format!("el_tcp_connect({}, {})", a0, a1);
        }
        if callee == "tcp_send" {
            let a0 = self.emit_expr(&args[0], Some(&Type::Int));
            let a1 = self.emit_expr(&args[1], Some(&Type::Str));
            return format!("el_tcp_send({}, {})", a0, a1);
        }
        if callee == "tcp_recv" {
            let a0 = self.emit_expr(&args[0], Some(&Type::Int));
            let a1 = self.emit_expr(&args[1], Some(&Type::Int));
            return format!("el_tcp_recv({}, {})", a0, a1);
        }
        if callee == "tcp_close" {
            let a0 = self.emit_expr(&args[0], Some(&Type::Int));
            return format!("el_tcp_close({})", a0);
        }
        if let Some((target_idx, resolved_fn)) = self
            .current_src_module()
            .module_calls
            .get(&(expr.span.line, expr.span.col))
            .cloned()
        {
            let sig = self.checked.modules[target_idx]
                .functions
                .get(&resolved_fn)
                .unwrap()
                .clone();
            if sig_is_generic(&sig) {
                return self.enqueue_spec_and_emit(target_idx, &resolved_fn, &sig, args, expr.span.line);
            }
            let cname = self.fn_c_name(target_idx, &resolved_fn);
            if sig.is_async {
                return self.emit_concurrent_launch(&cname, &sig, args, "el_future", expr.span.line);
            }
            return self.emit_fn_call(&cname, &sig, args);
        }
        let sig = self
            .current_src_module()
            .functions
            .get(callee)
            .unwrap()
            .clone();
        if sig_is_generic(&sig) {
            return self.enqueue_spec_and_emit(self.active_src_module, callee, &sig, args, expr.span.line);
        }
        let fn_name = if sig.is_extern {
            callee.to_string()
        } else {
            self.fn_c_name(self.active_src_module, callee)
        };
        if sig.is_async {
            return self.emit_concurrent_launch(&fn_name, &sig, args, "el_future", expr.span.line);
        }
        self.emit_fn_call(&fn_name, &sig, args)
    }

    fn enqueue_spec_and_emit(
        &mut self,
        src_mod: usize,
        fname: &str,
        sig: &FnSig,
        args: &[Expr],
        line: usize,
    ) -> String {
        let spec_tys: Vec<Type> = args
            .iter()
            .zip(sig.params.iter())
            .map(|(arg, (_, _, pty))| {
                if matches!(pty, Type::Trait { .. }) {
                    self.infer_expr_type(arg)
                } else {
                    pty.clone()
                }
            })
            .collect();
        let spec_key = self.spec_mangle_key(&spec_tys);
        let lookup = (src_mod, fname.to_string(), spec_key.clone());
        let spec_c_name = if let Some(existing) = self.emitted_specs.get(&lookup) {
            existing.clone()
        } else {
            let cname = format!(
                "{}sp_{}_{}__{}",
                self.checked.all_module_prefixes[self.module_idx],
                src_mod,
                fname,
                spec_key
            );
            let concrete_params: Vec<(String, ParamMode, Type)> = sig
                .params
                .iter()
                .zip(spec_tys.iter())
                .map(|((pn, pm, _), ct)| (pn.clone(), *pm, ct.clone()))
                .collect();
            let ret_c = self.c_type(&sig.return_type);
            let params_c = self.format_c_params(&concrete_params);
            writeln!(self.spec_protos, "static {} {}({});", ret_c, cname, params_c).unwrap();
            self.emitted_specs.insert(lookup, cname.clone());
            self.pending_specs
                .push((src_mod, fname.to_string(), spec_tys.clone()));
            cname
        };
        let concrete_sig = FnSig {
            module_idx: src_mod,
            name: fname.to_string(),
            params: sig
                .params
                .iter()
                .zip(spec_tys.iter())
                .map(|((pn, pm, _), ct)| (pn.clone(), *pm, ct.clone()))
                .collect(),
            return_type: sig.return_type.clone(),
            is_extern: false,
            is_async: sig.is_async,
        };
        if sig.is_async {
            return self.emit_concurrent_launch(&spec_c_name, &concrete_sig, args, "el_future", line);
        }
        self.emit_fn_call(&spec_c_name, &concrete_sig, args)
    }

    fn emit_method_call(
        &mut self,
        expr: &Expr,
        object: &Expr,
        method: &str,
        args: &[Expr],
    ) -> String {
        if let Some((emod, ename, variant)) = self
            .current_src_module()
            .enum_variants
            .get(&(expr.span.line, expr.span.col))
            .cloned()
        {
            let vinfo = self
                .checked
                .all_enums
                .get(&(emod, ename.clone()))
                .unwrap()
                .variants
                .iter()
                .find(|v| v.name == variant)
                .unwrap()
                .clone();
            let mut vals = Vec::new();
            for (arg, (fname, fty)) in args.iter().zip(vinfo.fields.iter()) {
                let ac = self.emit_expr(arg, Some(fty));
                vals.push((fname.clone(), ac, arg.clone(), fty.clone()));
            }
            let tmp = self.fresh_tmp("en");
            let cname = self.enum_c_name(emod, &ename);
            let finits: Vec<String> = vals
                .iter()
                .map(|(fnm, ac, _, _)| format!(".{} = {}", fnm, ac))
                .collect();
            self.emit_line(&format!(
                "{} {} = {{ .tag = {}_{}, .data.{} = {{ {} }} }};",
                cname,
                tmp,
                cname,
                variant,
                variant,
                finits.join(", ")
            ));
            for (_, _, aexpr, fty) in vals {
                self.zero_if_moved(&aexpr, &fty);
            }
            return tmp;
        }
        if let Some((target_idx, fn_name)) = self
            .current_src_module()
            .module_calls
            .get(&(expr.span.line, expr.span.col))
            .cloned()
        {
            if args.is_empty()
                && self
                    .checked
                    .all_structs
                    .contains_key(&(target_idx, fn_name.clone()))
            {
                return format!("(({}){{0}})", self.struct_c_name(target_idx, &fn_name));
            }
            let sig = self.checked.modules[target_idx]
                .functions
                .get(&fn_name)
                .unwrap()
                .clone();
            if sig_is_generic(&sig) {
                return self.enqueue_spec_and_emit(target_idx, &fn_name, &sig, args, expr.span.line);
            }
            let c_name = if sig.is_extern {
                fn_name
            } else {
                self.fn_c_name(target_idx, &fn_name)
            };
            if sig.is_async {
                return self.emit_concurrent_launch(&c_name, &sig, args, "el_future", expr.span.line);
            }
            return self.emit_fn_call(&c_name, &sig, args);
        }
        let obj_ty = self.infer_expr_type(object);
        if let Type::Struct { module_idx, name } = &obj_ty {
            let sinfo = self
                .checked
                .all_structs
                .get(&(*module_idx, name.clone()))
                .unwrap()
                .clone();
            if let Some(ms) = sinfo.methods.iter().find(|m| m.name == method).cloned() {
                return self.emit_struct_method_call(object, *module_idx, name, &ms, args);
            }
            if let Some((_, Type::Fn { params, ret })) =
                sinfo.fields.iter().find(|(fname, _)| fname == method).cloned()
            {
                let s_ct = self.c_type(&obj_ty);
                let oc = self.emit_expr(object, None);
                let stmp = self.fresh_tmp("sfobj");
                self.emit_line(&format!("{} {} = {};", s_ct, stmp, oc));
                let fexpr = format!("{}.{}", stmp, method);
                let out = self.emit_fn_value_call(&fexpr, false, &params, &ret, args);
                let free_tmp_obj = !matches!(
                    &object.kind,
                    ExprKind::Ident(_) | ExprKind::FieldAccess { .. } | ExprKind::Index { .. }
                );
                if free_tmp_obj && self.is_ty_owned(&obj_ty) {
                    self.emit_free_var(&stmp, &obj_ty);
                }
                return out;
            }
        }
        match (&obj_ty, method) {
            (Type::Arena, "bytes") => {
                let ac = self.emit_expr(object, None);
                let sz = self.emit_expr(&args[0], Some(&Type::Int));
                format!("el_arena_bytes({}, {}, {})", ac, sz, expr.span.line)
            }
            (Type::Arena, "reset") => {
                let ac = self.emit_expr(object, None);
                format!("el_arena_reset({})", ac)
            }
            (Type::Bytes, "as_ptr") => {
                let oc = self.emit_expr(object, None);
                format!("(({}).data)", oc)
            }
            (Type::Ptr(_), "read") => {
                let oc = self.emit_expr(object, None);
                format!("(*({}))", oc)
            }
            (Type::Ptr(inner), "write") => {
                let oc = self.emit_expr(object, None);
                let vc = self.emit_expr(&args[0], Some(inner));
                self.emit_line(&format!("*({}) = {};", oc, vc));
                "/* void */".into()
            }
            (Type::Ptr(_), "offset") => {
                let oc = self.emit_expr(object, None);
                let nc = self.emit_expr(&args[0], Some(&Type::Int));
                format!("(({}) + ({}))", oc, nc)
            }
            (Type::Ptr(_), "is_null") => {
                let oc = self.emit_expr(object, None);
                format!("(({}) == NULL)", oc)
            }
            (Type::Bytes, "len") | (Type::Str, "len") | (Type::List(_), "len") | (Type::Map(_, _), "len") => {
                let oc = self.emit_expr(object, None);
                format!("(({}).len)", oc)
            }
            (Type::Map(k_ty, v_ty), "contains") => {
                let oc = self.emit_expr(object, None);
                let kc = self.emit_expr(&args[0], Some(k_ty));
                let kv = format!("{}_{}", self.mangle(k_ty), self.mangle(v_ty));
                if **k_ty == Type::Str && is_temp_owned_str(&args[0]) {
                    let ktmp = self.fresh_tmp("mkey");
                    let btmp = self.fresh_tmp("mhas");
                    self.emit_line(&format!("el_str {} = {};", ktmp, kc));
                    self.emit_line(&format!("bool {} = el_map_{}_contains(&{}, {});", btmp, kv, oc, ktmp));
                    self.emit_line(&format!("el_str_free(&{});", ktmp));
                    btmp
                } else {
                    format!("el_map_{}_contains(&{}, {})", kv, oc, kc)
                }
            }
            (Type::Map(k_ty, v_ty), "get") => {
                self.register_result_type(v_ty);
                let oc = self.emit_expr(object, None);
                let kc = self.emit_expr(&args[0], Some(k_ty));
                let kv = format!("{}_{}", self.mangle(k_ty), self.mangle(v_ty));
                if **k_ty == Type::Str && is_temp_owned_str(&args[0]) {
                    let ktmp = self.fresh_tmp("mkey");
                    let rtmp = self.fresh_tmp("mres");
                    let rct = self.c_type(&Type::Result(v_ty.clone()));
                    self.emit_line(&format!("el_str {} = {};", ktmp, kc));
                    self.emit_line(&format!("{} {} = el_map_{}_try_get(&{}, {});", rct, rtmp, kv, oc, ktmp));
                    self.emit_line(&format!("el_str_free(&{});", ktmp));
                    rtmp
                } else {
                    format!("el_map_{}_try_get(&{}, {})", kv, oc, kc)
                }
            }
            (Type::Map(k_ty, v_ty), "remove") => {
                let ptr_c = self.emit_mut_ptr(object);
                let kc = self.emit_expr(&args[0], Some(k_ty));
                let kv = format!("{}_{}", self.mangle(k_ty), self.mangle(v_ty));
                if **k_ty == Type::Str && is_temp_owned_str(&args[0]) {
                    let ktmp = self.fresh_tmp("mkey");
                    let btmp = self.fresh_tmp("mrem");
                    self.emit_line(&format!("el_str {} = {};", ktmp, kc));
                    self.emit_line(&format!("bool {} = el_map_{}_remove({}, {});", btmp, kv, ptr_c, ktmp));
                    self.emit_line(&format!("el_str_free(&{});", ktmp));
                    btmp
                } else {
                    format!("el_map_{}_remove({}, {})", kv, ptr_c, kc)
                }
            }
            (Type::Map(k_ty, v_ty), "keys") => {
                self.register_list_type(k_ty);
                let oc = self.emit_expr(object, None);
                let kv = format!("{}_{}", self.mangle(k_ty), self.mangle(v_ty));
                format!("el_map_{}_keys(&{})", kv, oc)
            }
            (Type::Map(k_ty, v_ty), "values") => {
                self.register_list_type(v_ty);
                let oc = self.emit_expr(object, None);
                let kv = format!("{}_{}", self.mangle(k_ty), self.mangle(v_ty));
                format!("el_map_{}_values(&{})", kv, oc)
            }
            (Type::Array(_, len), "len") => format!("((int64_t){})", len),
            (Type::Str, "trim") => {
                let oc = self.emit_expr(object, None);
                if matches!(object.kind, ExprKind::Try(_)) {
                    let st = self.fresh_tmp("ts");
                    let out = self.fresh_tmp("tr");
                    self.emit_line(&format!("el_str {} = {};", st, oc));
                    self.emit_line(&format!("el_str {} = el_str_trim({});", out, st));
                    self.emit_line(&format!("el_str_free(&{});", st));
                    out
                } else {
                    format!("el_str_trim({})", oc)
                }
            }
            (Type::Str, "split") => {
                self.register_list_type(&Type::Str);
                let oc = self.emit_expr(object, None);
                let sc = self.emit_expr(&args[0], Some(&Type::Str));
                format!("el_str_split({}, {})", oc, sc)
            }
            (Type::Str, "contains") => {
                let oc = self.emit_expr(object, None);
                let sc = self.emit_expr(&args[0], Some(&Type::Str));
                format!("el_str_contains({}, {})", oc, sc)
            }
            (Type::Str, "starts_with") => {
                let oc = self.emit_expr(object, None);
                let sc = self.emit_expr(&args[0], Some(&Type::Str));
                format!("el_str_starts_with({}, {})", oc, sc)
            }
            (Type::Str, "ends_with") => {
                let oc = self.emit_expr(object, None);
                let sc = self.emit_expr(&args[0], Some(&Type::Str));
                format!("el_str_ends_with({}, {})", oc, sc)
            }
            (Type::Str, "slice") => {
                let oc = self.emit_expr(object, None);
                let s0 = self.emit_expr(&args[0], Some(&Type::Int));
                let s1 = self.emit_expr(&args[1], Some(&Type::Int));
                format!("el_str_slice({}, {}, {}, {})", oc, s0, s1, expr.span.line)
            }
            (Type::Str, "to_int") => {
                self.register_result_type(&Type::Int);
                let oc = self.emit_expr(object, None);
                format!("el_str_to_int({})", oc)
            }
            (ty, "to_str") if ty.is_integer() => {
                let oc = self.emit_expr(object, Some(ty));
                match ty {
                    Type::U8 | Type::U16 | Type::U32 | Type::U64 => {
                        format!("el_u64_to_str((uint64_t)({}))", oc)
                    }
                    _ => format!("el_i64_to_str((int64_t)({}))", oc),
                }
            }
            (Type::List(inner), "push") => {
                let ptr_c = self.emit_mut_ptr(object);
                let vc = self.emit_expr(&args[0], Some(inner));
                let key = self.mangle(inner);
                self.emit_line(&format!("el_list_{}_push({}, {});", key, ptr_c, vc));
                self.zero_if_moved(&args[0], inner);
                "/* void */".into()
            }
            (Type::List(inner), "pop") => {
                let ptr_c = self.emit_mut_ptr(object);
                let key = self.mangle(inner);
                format!("el_list_{}_pop({}, {})", key, ptr_c, expr.span.line)
            }
            (Type::Result(_), "is_ok") => {
                let oc = self.emit_expr(object, None);
                format!("(({}).ok)", oc)
            }
            (Type::Result(inner), "unwrap") => {
                let key = self.mangle(inner);
                if let ExprKind::Ident(_) = &object.kind {
                    let ptr_c = self.emit_mut_ptr(object);
                    format!("el_res_{}_unwrap({}, {})", key, ptr_c, expr.span.line)
                } else {
                    let oc = self.emit_expr(object, None);
                    let tmp = self.fresh_tmp("res");
                    self.emit_line(&format!("el_res_{} {} = {};", key, tmp, oc));
                    format!("el_res_{}_unwrap(&{}, {})", key, tmp, expr.span.line)
                }
            }
            (Type::Result(_), "error") => {
                let oc = self.emit_expr(object, None);
                format!("(({}).ok ? el_str_lit(\"\", 0) : ({}).err)", oc, oc)
            }
            (Type::Thread(inner), "join") => {
                let key = self.mangle(inner);
                self.register_thread_type(inner);
                if let ExprKind::Ident(_) = &object.kind {
                    let ptr_c = self.emit_mut_ptr(object);
                    format!("el_thread_{}_join({}, {})", key, ptr_c, expr.span.line)
                } else {
                    let oc = self.emit_expr(object, None);
                    let tmp = self.fresh_tmp("thr");
                    self.emit_line(&format!("el_thread_{} {} = {};", key, tmp, oc));
                    format!("el_thread_{}_join(&{}, {})", key, tmp, expr.span.line)
                }
            }
            (Type::Chan(inner), "send") => {
                let key = self.mangle(inner);
                self.register_chan_type(inner);
                let oc = self.emit_expr(object, None);
                let ch_tmp = self.fresh_tmp("ch");
                self.emit_line(&format!("el_chan_{} {} = {};", key, ch_tmp, oc));
                let vc = self.emit_expr(&args[0], Some(inner));
                let sent_tmp = self.fresh_tmp("sent");
                self.emit_line(&format!(
                    "bool {} = el_chan_{}_send({}, {});",
                    sent_tmp, key, ch_tmp, vc
                ));
                self.zero_if_moved(&args[0], inner);
                if !matches!(object.kind, ExprKind::Ident(_)) {
                    self.emit_line(&format!("el_chan_{}_free(&{});", key, ch_tmp));
                }
                sent_tmp
            }
            (Type::Chan(inner), "recv") => {
                let key = self.mangle(inner);
                self.register_chan_type(inner);
                let oc = self.emit_expr(object, None);
                if matches!(object.kind, ExprKind::Ident(_)) {
                    format!("el_chan_{}_recv({})", key, oc)
                } else {
                    let ch_tmp = self.fresh_tmp("ch");
                    let res_tmp = self.fresh_tmp("crec");
                    self.emit_line(&format!("el_chan_{} {} = {};", key, ch_tmp, oc));
                    self.emit_line(&format!(
                        "el_res_{} {} = el_chan_{}_recv({});",
                        key, res_tmp, key, ch_tmp
                    ));
                    self.emit_line(&format!("el_chan_{}_free(&{});", key, ch_tmp));
                    res_tmp
                }
            }
            (Type::Chan(inner), "try_recv") => {
                let key = self.mangle(inner);
                self.register_chan_type(inner);
                let oc = self.emit_expr(object, None);
                if matches!(object.kind, ExprKind::Ident(_)) {
                    format!("el_chan_{}_try_recv({})", key, oc)
                } else {
                    let ch_tmp = self.fresh_tmp("ch");
                    let res_tmp = self.fresh_tmp("ctry");
                    self.emit_line(&format!("el_chan_{} {} = {};", key, ch_tmp, oc));
                    self.emit_line(&format!(
                        "el_res_{} {} = el_chan_{}_try_recv({});",
                        key, res_tmp, key, ch_tmp
                    ));
                    self.emit_line(&format!("el_chan_{}_free(&{});", key, ch_tmp));
                    res_tmp
                }
            }
            (Type::Chan(inner), "close") => {
                let key = self.mangle(inner);
                self.register_chan_type(inner);
                let oc = self.emit_expr(object, None);
                if matches!(object.kind, ExprKind::Ident(_)) {
                    self.emit_line(&format!("el_chan_{}_close({});", key, oc));
                } else {
                    let ch_tmp = self.fresh_tmp("ch");
                    self.emit_line(&format!("el_chan_{} {} = {};", key, ch_tmp, oc));
                    self.emit_line(&format!("el_chan_{}_close({});", key, ch_tmp));
                    self.emit_line(&format!("el_chan_{}_free(&{});", key, ch_tmp));
                }
                "/* void */".into()
            }
            (Type::Mutex(inner), "get") | (Type::RwLock(inner), "get") => {
                let is_rw = matches!(obj_ty, Type::RwLock(_));
                let key = self.mangle(inner);
                let prefix = if is_rw { "el_rwlock" } else { "el_mutex" };
                if is_rw {
                    self.register_rwlock_type(inner);
                } else {
                    self.register_mutex_type(inner);
                }
                let oc = self.emit_expr(object, None);
                if matches!(object.kind, ExprKind::Ident(_)) {
                    format!("{}_{}_get({})", prefix, key, oc)
                } else {
                    let stmp = self.fresh_tmp("syn");
                    let rtmp = self.fresh_tmp("sget");
                    let sct = self.c_type(&obj_ty);
                    let rct = self.c_type(inner);
                    self.emit_line(&format!("{} {} = {};", sct, stmp, oc));
                    self.emit_line(&format!("{} {} = {}_{}_get({});", rct, rtmp, prefix, key, stmp));
                    self.emit_line(&format!("{}_{}_free(&{});", prefix, key, stmp));
                    rtmp
                }
            }
            (Type::Mutex(inner), "set") | (Type::RwLock(inner), "set") => {
                let is_rw = matches!(obj_ty, Type::RwLock(_));
                let key = self.mangle(inner);
                let prefix = if is_rw { "el_rwlock" } else { "el_mutex" };
                if is_rw {
                    self.register_rwlock_type(inner);
                } else {
                    self.register_mutex_type(inner);
                }
                let oc = self.emit_expr(object, None);
                let stmp = self.fresh_tmp("syn");
                let sct = self.c_type(&obj_ty);
                self.emit_line(&format!("{} {} = {};", sct, stmp, oc));
                let vc = self.emit_expr(&args[0], Some(inner));
                self.emit_line(&format!("{}_{}_set({}, {});", prefix, key, stmp, vc));
                self.zero_if_moved(&args[0], inner);
                if !matches!(object.kind, ExprKind::Ident(_)) {
                    self.emit_line(&format!("{}_{}_free(&{});", prefix, key, stmp));
                }
                "/* void */".into()
            }
            (Type::Mutex(inner), "lock")
            | (Type::RwLock(inner), "write")
            | (Type::RwLock(inner), "read") => {
                let is_rw = matches!(obj_ty, Type::RwLock(_));
                let is_read = method == "read";
                let key = self.mangle(inner);
                let prefix = if is_rw { "el_rwlock" } else { "el_mutex" };
                if is_rw {
                    self.register_rwlock_type(inner);
                } else {
                    self.register_mutex_type(inner);
                }
                let ret_ty = self.infer_expr_type(expr);
                self.emit_sync_cb(object, &obj_ty, inner, is_rw, is_read, prefix, &key, &args[0], &ret_ty)
            }
            _ => "0".into(),
        }
    }

    fn can_print_ty(&self, ty: &Type) -> bool {
        if ty.is_numeric() || matches!(ty, Type::Bool | Type::Str) {
            return true;
        }
        match ty {
            Type::List(inner) | Type::Array(inner, _) => self.can_print_ty(inner),
            Type::Map(k, v) => self.can_print_ty(k) && self.can_print_ty(v),
            Type::Struct { module_idx, name } => self
                .checked
                .all_structs
                .get(&(*module_idx, name.clone()))
                .map(|s| s.fields.iter().all(|(_, fty)| self.can_print_ty(fty)))
                .unwrap_or(false),
            Type::Enum { module_idx, name } => self
                .checked
                .all_enums
                .get(&(*module_idx, name.clone()))
                .map(|e| {
                    e.variants
                        .iter()
                        .all(|v| v.fields.iter().all(|(_, fty)| self.can_print_ty(fty)))
                })
                .unwrap_or(false),
            _ => false,
        }
    }

    fn emit_wait_handle_runtime(
        &mut self,
        handle_prefix: &str,
        method_name: &str,
        noun: &str,
        keys: &[String],
        type_map: &HashMap<String, Type>,
    ) {
        for key in keys {
            let inner = type_map.get(key).unwrap().clone();
            let tname = format!("{}_{}", handle_prefix, key);
            writeln!(
                self.decls,
                "typedef struct {{ pthread_t handle; bool active; bool joined; }} {};",
                tname
            )
            .unwrap();
            if inner == Type::Void {
                writeln!(
                    self.decls,
                    "static inline void {tname}_{method_name}({tname}* t, int line) {{
    if (!t->active || t->joined) {{
        fprintf(stderr, \"ELang runtime error at line %d: {noun} already awaited or moved\\n\", line);
        exit(1);
    }}
    void* raw = NULL;
    if (pthread_join(t->handle, &raw) != 0) {{
        fprintf(stderr, \"ELang runtime error at line %d: pthread_join failed\\n\", line);
        exit(1);
    }}
    if (raw) free(raw);
    t->joined = true;
    t->active = false;
}}
static inline void {tname}_free({tname}* t) {{
    if (t->active && !t->joined) {{
        void* raw = NULL;
        pthread_join(t->handle, &raw);
        if (raw) free(raw);
        t->joined = true;
        t->active = false;
    }}
}}"
                )
                .unwrap();
            } else {
                let ret_c = self.c_type(&inner);
                let free_ret = self.format_free_stmt("val", &inner);
                writeln!(
                    self.decls,
                    "static inline {ret_c} {tname}_{method_name}({tname}* t, int line) {{
    if (!t->active || t->joined) {{
        fprintf(stderr, \"ELang runtime error at line %d: {noun} already awaited or moved\\n\", line);
        exit(1);
    }}
    void* raw = NULL;
    if (pthread_join(t->handle, &raw) != 0 || !raw) {{
        fprintf(stderr, \"ELang runtime error at line %d: pthread_join failed\\n\", line);
        exit(1);
    }}
    {ret_c} val = *({ret_c}*)raw;
    free(raw);
    t->joined = true;
    t->active = false;
    return val;
}}
static inline void {tname}_free({tname}* t) {{
    if (t->active && !t->joined) {{
        void* raw = NULL;
        pthread_join(t->handle, &raw);
        if (raw) {{
            {ret_c} val = *({ret_c}*)raw;
            {free_ret}
            free(raw);
        }}
        t->joined = true;
        t->active = false;
    }}
}}"
                )
                .unwrap();
            }
        }
    }

    fn emit_await(&mut self, expr: &Expr, inner: &Expr) -> String {
        let fut_ty = self.infer_expr_type(inner);
        let inner_ty = match &fut_ty {
            Type::Future(t) => (**t).clone(),
            _ => Type::Void,
        };
        let key = self.mangle(&inner_ty);
        self.register_future_type(&inner_ty);
        if matches!(inner.kind, ExprKind::Ident(_)) {
            let ptr_c = self.emit_mut_ptr(inner);
            format!("el_future_{}_await({}, {})", key, ptr_c, expr.span.line)
        } else {
            let oc = self.emit_expr(inner, None);
            let tmp = self.fresh_tmp("fut");
            self.emit_line(&format!("el_future_{} {} = {};", key, tmp, oc));
            format!("el_future_{}_await(&{}, {})", key, tmp, expr.span.line)
        }
    }

    fn emit_spawn(&mut self, expr: &Expr, args: &[Expr]) -> String {
        let (target_mod, fname) = self
            .current_src_module()
            .spawn_targets
            .get(&(expr.span.line, expr.span.col))
            .cloned()
            .unwrap();
        let sig = self.checked.modules[target_mod]
            .functions
            .get(&fname)
            .unwrap()
            .clone();
        let fn_c = self.fn_c_name(target_mod, &fname);
        self.emit_concurrent_launch(&fn_c, &sig, args, "el_thread", expr.span.line)
    }

    fn emit_concurrent_launch(
        &mut self,
        fn_c: &str,
        sig: &FnSig,
        args: &[Expr],
        handle_prefix: &str,
        line: usize,
    ) -> String {
        let ret_ty = sig.return_type.clone();
        let h_key = self.mangle(&ret_ty);
        if handle_prefix == "el_future" {
            self.register_future_type(&ret_ty);
        } else {
            self.register_thread_type(&ret_ty);
        }
        self.spawn_counter += 1;
        let id = self.spawn_counter;
        let prefix = &self.checked.all_module_prefixes[self.module_idx];
        let sname = format!("{}spw_args_{}", prefix, id);
        let tname = format!("{}spw_fn_{}", prefix, id);

        writeln!(self.spec_protos, "typedef struct {{").unwrap();
        if sig.params.is_empty() {
            writeln!(self.spec_protos, "    int _unused;").unwrap();
        } else {
            for (pname, _, pty) in &sig.params {
                let ct = self.c_type(pty);
                writeln!(self.spec_protos, "    {} {};", ct, c_ident(pname)).unwrap();
            }
        }
        writeln!(self.spec_protos, "}} {};", sname).unwrap();

        let call_args: Vec<String> = sig
            .params
            .iter()
            .map(|(pname, _, _)| format!("a.{}", c_ident(pname)))
            .collect();
        writeln!(
            self.spec_protos,
            "static void* {}(void* raw) {{\n    {} a = *({}*)raw;\n    free(raw);",
            tname, sname, sname
        )
        .unwrap();
        if ret_ty == Type::Void {
            writeln!(self.spec_protos, "    {}({});", fn_c, call_args.join(", ")).unwrap();
            for (pname, mode, pty) in &sig.params {
                if *mode == ParamMode::Read && self.is_ty_owned(pty) {
                    let fstmt = self.format_free_stmt(&format!("a.{}", c_ident(pname)), pty);
                    writeln!(self.spec_protos, "    {}", fstmt).unwrap();
                }
            }
            writeln!(self.spec_protos, "    return NULL;\n}}").unwrap();
        } else {
            let rct = self.c_type(&ret_ty);
            writeln!(
                self.spec_protos,
                "    {}* res = ({}*)malloc(sizeof({}));\n    if (!res) {{ fprintf(stderr, \"ELang runtime error: out of memory\\n\"); exit(1); }}\n    *res = {}({});",
                rct, rct, rct, fn_c, call_args.join(", ")
            )
            .unwrap();
            for (pname, mode, pty) in &sig.params {
                if *mode == ParamMode::Read && self.is_ty_owned(pty) {
                    let fstmt = self.format_free_stmt(&format!("a.{}", c_ident(pname)), pty);
                    writeln!(self.spec_protos, "    {}", fstmt).unwrap();
                }
            }
            writeln!(self.spec_protos, "    return (void*)res;\n}}").unwrap();
        }

        let box_tmp = self.fresh_tmp("spw_box");
        self.emit_line(&format!(
            "{}* {} = ({}*)calloc(1, sizeof({}));",
            sname, box_tmp, sname, sname
        ));
        self.emit_line(&format!(
            "if (!{}) {{ fprintf(stderr, \"ELang runtime error: out of memory\\n\"); exit(1); }}",
            box_tmp
        ));
        for (arg, (pname, mode, pty)) in args.iter().zip(sig.params.iter()) {
            let ac = self.emit_expr(arg, Some(pty));
            let cpn = c_ident(pname);
            let should_clone = *mode == ParamMode::Read
                && (pty.is_thread_shared() || (handle_prefix == "el_future" && self.is_ty_owned(pty)))
                && matches!(
                    arg.kind,
                    ExprKind::Ident(_) | ExprKind::FieldAccess { .. } | ExprKind::Index { .. }
                );
            if should_clone {
                let cloned = self.format_clone_expr(&ac, pty);
                self.emit_line(&format!("{}->{} = {};", box_tmp, cpn, cloned));
            } else {
                self.emit_line(&format!("{}->{} = {};", box_tmp, cpn, ac));
                self.zero_if_moved(arg, pty);
            }
        }
        let thr_tmp = self.fresh_tmp("thr_h");
        self.emit_line(&format!(
            "{}_{} {} = {{ .active = true, .joined = false }};",
            handle_prefix, h_key, thr_tmp
        ));
        self.emit_line(&format!(
            "if (pthread_create(&{}.handle, NULL, {}, {}) != 0) {{ free({}); fprintf(stderr, \"ELang runtime error at line {}: pthread_create failed\\n\"); exit(1); }}",
            thr_tmp, tname, box_tmp, box_tmp, line
        ));
        thr_tmp
    }

    fn emit_struct_method_call(
        &mut self,
        object: &Expr,
        struct_mod: usize,
        struct_name: &str,
        ms: &MethodSig,
        args: &[Expr],
    ) -> String {
        let mut arg_strs = Vec::new();
        let mut post_zero: Vec<(Expr, Type)> = Vec::new();
        let self_ty = Type::Struct {
            module_idx: struct_mod,
            name: struct_name.to_string(),
        };
        match ms.self_mode {
            ParamMode::Read => {
                arg_strs.push(self.emit_expr(object, Some(&self_ty)));
            }
            ParamMode::Mut => {
                arg_strs.push(self.emit_mut_ptr(object));
            }
            ParamMode::Take => {
                arg_strs.push(self.emit_expr(object, Some(&self_ty)));
                post_zero.push((object.clone(), self_ty));
            }
        }
        for (arg, (_, mode, pty)) in args.iter().zip(ms.params.iter()) {
            match mode {
                ParamMode::Mut => {
                    arg_strs.push(self.emit_mut_ptr(arg));
                }
                ParamMode::Read => {
                    let ac = self.emit_expr(arg, Some(pty));
                    if matches!(pty, Type::Fn { .. })
                        && matches!(
                            arg.kind,
                            ExprKind::Lambda { .. }
                                | ExprKind::Call { .. }
                                | ExprKind::CallExpr { .. }
                                | ExprKind::MethodCall { .. }
                        )
                    {
                        let tmp = self.fresh_tmp("larg");
                        let ct = self.c_type(pty);
                        self.emit_line(&format!("{} {} = {};", ct, tmp, ac));
                        arg_strs.push(tmp.clone());
                        post_zero.push((
                            Expr {
                                kind: ExprKind::Ident(tmp),
                                span: arg.span,
                            },
                            pty.clone(),
                        ));
                    } else {
                        arg_strs.push(ac);
                    }
                }
                ParamMode::Take => {
                    arg_strs.push(self.emit_expr(arg, Some(pty)));
                    post_zero.push((arg.clone(), pty.clone()));
                }
            }
        }
        let cname = self.struct_method_c_name(struct_mod, struct_name, &ms.name);
        let call_expr = format!("{}({})", cname, arg_strs.join(", "));
        if post_zero.is_empty() {
            call_expr
        } else if ms.return_type == Type::Void {
            self.emit_line(&format!("{};", call_expr));
            for (a, t) in post_zero {
                if let ExprKind::Ident(ref n) = a.kind {
                    if n.starts_with("__el_larg_") {
                        self.emit_free_var(n, &t);
                        continue;
                    }
                }
                self.zero_if_moved(&a, &t);
            }
            "/* void */".into()
        } else {
            let tmp = self.fresh_tmp("mcall");
            let ct = self.c_type(&ms.return_type);
            self.emit_line(&format!("{} {} = {};", ct, tmp, call_expr));
            for (a, t) in post_zero {
                if let ExprKind::Ident(ref n) = a.kind {
                    if n.starts_with("__el_larg_") {
                        self.emit_free_var(n, &t);
                        continue;
                    }
                }
                self.zero_if_moved(&a, &t);
            }
            tmp
        }
    }

    fn emit_fn_call(&mut self, fn_c_name: &str, sig: &FnSig, args: &[Expr]) -> String {
        let mut arg_strs = Vec::new();
        let mut post_zero: Vec<(Expr, Type)> = Vec::new();
        let mut post_free: Vec<(String, Type)> = Vec::new();
        for (arg, (_, mode, pty)) in args.iter().zip(sig.params.iter()) {
            match mode {
                ParamMode::Mut => {
                    if let ExprKind::Ident(name) = &arg.kind {
                        let cn = c_ident(name);
                        if self.mut_params.contains(name) {
                            arg_strs.push(cn);
                        } else {
                            arg_strs.push(format!("&{}", cn));
                        }
                    } else {
                        let lv = self.emit_lvalue_expr(arg);
                        arg_strs.push(format!("&{}", lv));
                    }
                }
                ParamMode::Read => {
                    let ac = self.emit_expr(arg, Some(pty));
                    if matches!(pty, Type::Fn { .. })
                        && matches!(
                            arg.kind,
                            ExprKind::Lambda { .. }
                                | ExprKind::Call { .. }
                                | ExprKind::CallExpr { .. }
                                | ExprKind::MethodCall { .. }
                        )
                    {
                        let tmp = self.fresh_tmp("larg");
                        let ct = self.c_type(pty);
                        self.emit_line(&format!("{} {} = {};", ct, tmp, ac));
                        arg_strs.push(tmp.clone());
                        post_free.push((tmp, pty.clone()));
                    } else {
                        arg_strs.push(ac);
                    }
                }
                ParamMode::Take => {
                    arg_strs.push(self.emit_expr(arg, Some(pty)));
                    post_zero.push((arg.clone(), pty.clone()));
                }
            }
        }
        let call_expr = format!("{}({})", fn_c_name, arg_strs.join(", "));
        if post_zero.is_empty() && post_free.is_empty() {
            call_expr
        } else if sig.return_type == Type::Void {
            self.emit_line(&format!("{};", call_expr));
            for (a, t) in post_zero {
                self.zero_if_moved(&a, &t);
            }
            for (n, t) in post_free {
                self.emit_free_var(&n, &t);
            }
            "/* void */".into()
        } else {
            let tmp = self.fresh_tmp("call");
            let ct = self.c_type(&sig.return_type);
            self.emit_line(&format!("{} {} = {};", ct, tmp, call_expr));
            for (a, t) in post_zero {
                self.zero_if_moved(&a, &t);
            }
            for (n, t) in post_free {
                self.emit_free_var(&n, &t);
            }
            tmp
        }
    }

    fn ensure_fn_wrapper(&mut self, target_mod: usize, fn_name: &str, sig: &FnSig) -> String {
        if let Some(existing) = self.fn_wrap_emitted.get(&(target_mod, fn_name.to_string())) {
            return existing.clone();
        }
        let target_c = self.fn_c_name(target_mod, fn_name);
        let wrap_name = format!("el_fnwrap_{}", target_c);
        self.fn_wrap_emitted
            .insert((target_mod, fn_name.to_string()), wrap_name.clone());

        let ret_c = self.c_type(&sig.return_type);
        let mut c_params = vec!["void* _raw_env".to_string()];
        let mut arg_names = Vec::new();
        for (i, (_, _, pty)) in sig.params.iter().enumerate() {
            let ct = self.c_type(pty);
            let an = format!("_a{}", i);
            c_params.push(format!("{} {}", ct, an));
            arg_names.push(an);
        }
        writeln!(
            self.spec_protos,
            "static {} {}({}) {{",
            ret_c,
            wrap_name,
            c_params.join(", ")
        )
        .unwrap();
        writeln!(self.spec_protos, "    (void)_raw_env;").unwrap();
        if sig.return_type == Type::Void {
            writeln!(
                self.spec_protos,
                "    {}({});\n}}\n",
                target_c,
                arg_names.join(", ")
            )
            .unwrap();
        } else {
            writeln!(
                self.spec_protos,
                "    return {}({});\n}}\n",
                target_c,
                arg_names.join(", ")
            )
            .unwrap();
        }
        wrap_name
    }

    fn emit_lambda_core(
        &mut self,
        body: &[Stmt],
        is_expr_body: bool,
        span: crate::token::Span,
        mut_first: bool,
    ) -> (
        String,
        bool,
        String,
        String,
        crate::checker::ClosureMeta,
    ) {
        let meta = self
            .current_src_module()
            .closures
            .get(&(span.line, span.col))
            .unwrap()
            .clone();

        self.closure_counter += 1;
        let id = self.closure_counter;
        let prefix = self.checked.all_module_prefixes[self.module_idx].clone();
        let lam_fn_name = format!("{}lam_fn_{}", prefix, id);
        let env_name = format!("{}lam_env_{}", prefix, id);
        let free_name = format!("{}lam_free_{}", prefix, id);

        let has_captures = !meta.captures.is_empty();
        if has_captures {
            writeln!(self.spec_protos, "typedef struct {{").unwrap();
            writeln!(self.spec_protos, "    el_closure_env_hdr hdr;").unwrap();
            for (cname, cty) in &meta.captures {
                let ct = self.c_type(cty);
                writeln!(self.spec_protos, "    {} {};", ct, c_ident(cname)).unwrap();
            }
            writeln!(self.spec_protos, "}} {};", env_name).unwrap();

            let has_owned_cap = meta.captures.iter().any(|(_, t)| self.is_ty_owned(t));
            if has_owned_cap {
                writeln!(
                    self.spec_protos,
                    "static void {}(void* _raw) {{\n    {}* _e = ({}*)_raw;",
                    free_name, env_name, env_name
                )
                .unwrap();
                for (cname, cty) in &meta.captures {
                    if self.is_ty_owned(cty) {
                        let fstmt =
                            self.format_free_stmt(&format!("_e->{}", c_ident(cname)), cty);
                        writeln!(self.spec_protos, "    {}", fstmt).unwrap();
                    }
                }
                writeln!(self.spec_protos, "}}\n").unwrap();
            }
        }

        let ret_c = self.c_type(&meta.ret);
        let mut c_params = vec!["void* _raw_env".to_string()];
        for (idx, (pname, _, pty)) in meta.params.iter().enumerate() {
            let ct = self.c_type(pty);
            if idx == 0 && mut_first {
                c_params.push(format!("{}* {}", ct, c_ident(pname)));
            } else {
                c_params.push(format!("{} {}", ct, c_ident(pname)));
            }
        }
        let header_line = format!("static {} {}({}) {{", ret_c, lam_fn_name, c_params.join(", "));

        let prev_out = std::mem::take(&mut self.out);
        let prev_indent = self.indent;
        let prev_scopes = std::mem::take(&mut self.scopes);
        let prev_loop_stack = std::mem::take(&mut self.loop_stack);
        let prev_vars = std::mem::take(&mut self.var_types);
        let prev_muts = std::mem::take(&mut self.mut_params);
        let prev_bindings = std::mem::take(&mut self.trait_param_map);
        let prev_ret_ty = self.current_ret_ty.replace(meta.ret.clone());

        self.indent = 0;
        self.emit_line(&header_line);
        self.indent += 1;
        self.push_scope();
        if has_captures {
            self.emit_line(&format!("{}* _env = ({}*)_raw_env;", env_name, env_name));
            self.emit_line("(void)_env;");
            for (cname, cty) in &meta.captures {
                let ct = self.c_type(cty);
                let cn = c_ident(cname);
                self.emit_line(&format!("{} {} = _env->{};", ct, cn, cn));
                self.var_types.insert(cname.clone(), cty.clone());
            }
        } else {
            self.emit_line("(void)_raw_env;");
        }
        for (idx, (pname, _, pty)) in meta.params.iter().enumerate() {
            self.var_types.insert(pname.clone(), pty.clone());
            if idx == 0 && mut_first {
                self.mut_params.insert(pname.clone());
            }
        }

        if is_expr_body {
            if meta.ret == Type::Void {
                for s in body {
                    self.emit_stmt(s);
                }
                self.pop_scope_and_cleanup();
            } else if let Some(Stmt::Expr {
                expr: ret_expr,
                span: ret_span,
            }) = body.first()
            {
                let ret_stmt = Stmt::Return {
                    value: Some(ret_expr.clone()),
                    span: *ret_span,
                };
                self.emit_stmt(&ret_stmt);
                self.scopes.pop();
            } else {
                self.pop_scope_and_cleanup();
            }
        } else {
            for s in body {
                self.emit_stmt(s);
            }
            self.pop_scope_and_cleanup();
        }
        self.indent -= 1;
        self.emit_line("}");

        let lam_code = std::mem::replace(&mut self.out, prev_out);
        self.indent = prev_indent;
        self.scopes = prev_scopes;
        self.loop_stack = prev_loop_stack;
        self.var_types = prev_vars;
        self.mut_params = prev_muts;
        self.trait_param_map = prev_bindings;
        self.current_ret_ty = prev_ret_ty;

        self.spec_protos.push_str(&lam_code);
        self.spec_protos.push('\n');

        (lam_fn_name, has_captures, env_name, free_name, meta)
    }

    fn emit_lambda_env_alloc(
        &mut self,
        env_name: &str,
        free_name: &str,
        meta: &crate::checker::ClosureMeta,
    ) -> String {
        let env_var = self.fresh_tmp("env");
        let free_fn_c = if meta.captures.iter().any(|(_, t)| self.is_ty_owned(t)) {
            free_name
        } else {
            "NULL"
        };
        self.emit_line(&format!(
            "{}* {} = ({}*)malloc(sizeof({}));",
            env_name, env_var, env_name, env_name
        ));
        self.emit_line(&format!(
            "if (!{}) {{ fprintf(stderr, \"ELang runtime error: out of memory\\n\"); exit(1); }}",
            env_var
        ));
        self.emit_line(&format!("{}->hdr.rc = 1;", env_var));
        self.emit_line(&format!("{}->hdr.free_fn = {};", env_var, free_fn_c));
        for (cname, cty) in &meta.captures {
            let cn = c_ident(cname);
            let src = if self.mut_params.contains(cname) {
                format!("(*{})", cn)
            } else {
                cn.clone()
            };
            let cloned = self.format_clone_expr(&src, cty);
            self.emit_line(&format!("{}->{} = {};", env_var, cn, cloned));
        }
        env_var
    }

    fn emit_lambda(
        &mut self,
        _params: &[crate::ast::LambdaParam],
        body: &[Stmt],
        is_expr_body: bool,
        span: crate::token::Span,
    ) -> String {
        let (lam_fn_name, has_captures, env_name, free_name, meta) =
            self.emit_lambda_core(body, is_expr_body, span, false);
        let fn_ty = Type::Fn {
            params: meta.params.iter().map(|(_, _, t)| t.clone()).collect(),
            ret: Box::new(meta.ret.clone()),
        };
        let fn_c_struct = self.c_type(&fn_ty);

        if has_captures {
            let env_var = self.emit_lambda_env_alloc(&env_name, &free_name, &meta);
            format!(
                "(({}){{ .fn = {}, .env = (el_closure_env_hdr*){} }})",
                fn_c_struct, lam_fn_name, env_var
            )
        } else {
            format!(
                "(({}){{ .fn = {}, .env = NULL }})",
                fn_c_struct, lam_fn_name
            )
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_sync_cb(
        &mut self,
        object: &Expr,
        obj_ty: &Type,
        inner: &Type,
        is_rw: bool,
        is_read: bool,
        prefix: &str,
        key: &str,
        cb: &Expr,
        ret_ty: &Type,
    ) -> String {
        let lock_stmt = if is_rw {
            if is_read {
                "pthread_rwlock_rdlock(&{s}.ptr->rw);"
            } else {
                "pthread_rwlock_wrlock(&{s}.ptr->rw);"
            }
        } else {
            "pthread_mutex_lock(&{s}.ptr->mu);"
        };
        let unlock_stmt = if is_rw {
            "pthread_rwlock_unlock(&{s}.ptr->rw);"
        } else {
            "pthread_mutex_unlock(&{s}.ptr->mu);"
        };

        let oc = self.emit_expr(object, None);
        let stmp = self.fresh_tmp("syn");
        let sct = self.c_type(obj_ty);
        self.emit_line(&format!("{} {} = {};", sct, stmp, oc));
        let lock_line = lock_stmt.replace("{s}", &stmp);
        let unlock_line = unlock_stmt.replace("{s}", &stmp);

        if let ExprKind::Lambda {
            body,
            is_expr_body,
            span,
            ..
        } = &cb.kind
        {
            let is_mut0 = self
                .current_src_module()
                .closures
                .get(&(span.line, span.col))
                .is_some_and(|m| m.params.first().is_some_and(|(_, pm, _)| *pm == ParamMode::Mut));
            if is_mut0 {
                let (lam_fn, has_caps, env_name, free_name, meta) =
                    self.emit_lambda_core(body, *is_expr_body, *span, true);
                let env_var = if has_caps {
                    Some(self.emit_lambda_env_alloc(&env_name, &free_name, &meta))
                } else {
                    None
                };
                let env_arg = env_var
                    .as_ref()
                    .map(|e| format!("(void*){}", e))
                    .unwrap_or_else(|| "NULL".into());
                self.emit_line(&lock_line);
                let out = if *ret_ty == Type::Void {
                    self.emit_line(&format!("{}({}, &{}.ptr->val);", lam_fn, env_arg, stmp));
                    "/* void */".into()
                } else {
                    let rtmp = self.fresh_tmp("sres");
                    let rct = self.c_type(ret_ty);
                    self.emit_line(&format!(
                        "{} {} = {}({}, &{}.ptr->val);",
                        rct, rtmp, lam_fn, env_arg, stmp
                    ));
                    rtmp
                };
                self.emit_line(&unlock_line);
                if let Some(ev) = env_var {
                    self.emit_line(&format!(
                        "if ({}->hdr.free_fn) {}->hdr.free_fn((void*){});",
                        ev, ev, ev
                    ));
                    self.emit_line(&format!("free((void*){});", ev));
                }
                if !matches!(object.kind, ExprKind::Ident(_)) {
                    self.emit_line(&format!("{}_{}_free(&{});", prefix, key, stmp));
                }
                return out;
            }
        }

        let fn_ty = Type::Fn {
            params: vec![inner.clone()],
            ret: Box::new(ret_ty.clone()),
        };
        let fn_ct = self.c_type(&fn_ty);
        let fv_c = self.emit_expr(cb, Some(&fn_ty));
        let fv_tmp = self.fresh_tmp("sfv");
        self.emit_line(&format!("{} {} = {};", fn_ct, fv_tmp, fv_c));
        self.emit_line(&lock_line);
        let out = if *ret_ty == Type::Void {
            self.emit_line(&format!(
                "{}.fn((void*){}.env, {}.ptr->val);",
                fv_tmp, fv_tmp, stmp
            ));
            "/* void */".into()
        } else {
            let rtmp = self.fresh_tmp("sres");
            let rct = self.c_type(ret_ty);
            self.emit_line(&format!(
                "{} {} = {}.fn((void*){}.env, {}.ptr->val);",
                rct, rtmp, fv_tmp, fv_tmp, stmp
            ));
            rtmp
        };
        self.emit_line(&unlock_line);
        if matches!(
            cb.kind,
            ExprKind::Lambda { .. }
                | ExprKind::Call { .. }
                | ExprKind::CallExpr { .. }
                | ExprKind::MethodCall { .. }
        ) {
            self.emit_free_var(&fv_tmp, &fn_ty);
        }
        if !matches!(object.kind, ExprKind::Ident(_)) {
            self.emit_line(&format!("{}_{}_free(&{});", prefix, key, stmp));
        }
        out
    }

    fn emit_try(&mut self, expr: &Expr, inner: &Expr) -> String {
        let out_ty = self.infer_expr_type(expr);
        let inner_ty = self.infer_expr_type(inner);
        let ret_ty = self
            .current_ret_ty
            .clone()
            .unwrap_or_else(|| Type::Result(Box::new(out_ty.clone())));
        let ret_inner = match &ret_ty {
            Type::Result(r) => r.as_ref().clone(),
            _ => out_ty.clone(),
        };
        let ret_key = self.mangle(&ret_inner);
        self.register_result_type(&ret_inner);

        if let Type::Result(val_ty) = inner_ty {
            let val_ty = *val_ty;
            let inner_key = self.mangle(&val_ty);
            self.register_result_type(&val_ty);
            let res_c = self.emit_expr(inner, Some(&Type::Result(Box::new(val_ty.clone()))));
            let rtmp = self.fresh_tmp("try");
            self.emit_line(&format!("el_res_{} {} = {};", inner_key, rtmp, res_c));
            self.zero_if_moved(inner, &Type::Result(Box::new(val_ty.clone())));
            self.emit_line(&format!("if (EL_UNLIKELY(!{}.ok)) {{", rtmp));
            self.indent += 1;
            let err_var = self.fresh_tmp("terr");
            self.emit_line(&format!("el_str {} = {}.err;", err_var, rtmp));
            self.emit_all_scopes_cleanup();
            self.emit_line(&format!(
                "return (el_res_{}){{ .ok = false, .err = {} }};",
                ret_key, err_var
            ));
            self.indent -= 1;
            self.emit_line("}");
            if out_ty == Type::Void {
                "/* void */".into()
            } else {
                format!("{}.value", rtmp)
            }
        } else {
            // str? parsed into out_ty numeric type
            let s_c = self.emit_expr(inner, Some(&Type::Str));
            let stmp = self.fresh_tmp("trys");
            let vtmp = self.fresh_tmp("tryv");
            let oktmp = self.fresh_tmp("tryok");
            self.emit_line(&format!("el_str {} = {};", stmp, s_c));
            let (decl_line, err_lit) = match out_ty {
                Type::Int => (
                    format!(
                        "int64_t {} = 0; bool {} = el_parse_i64({}, &{});",
                        vtmp, oktmp, stmp, vtmp
                    ),
                    "el_str_lit(\"invalid integer\", 15)",
                ),
                Type::I8 => {
                    let w = self.fresh_tmp("tw");
                    (
                        format!(
                            "int64_t {} = 0; bool {} = el_parse_i64({}, &{}) && {} >= INT8_MIN && {} <= INT8_MAX; int8_t {} = (int8_t){};",
                            w, oktmp, stmp, w, w, w, vtmp, w
                        ),
                        "el_str_lit(\"invalid integer\", 15)",
                    )
                }
                Type::I16 => {
                    let w = self.fresh_tmp("tw");
                    (
                        format!(
                            "int64_t {} = 0; bool {} = el_parse_i64({}, &{}) && {} >= INT16_MIN && {} <= INT16_MAX; int16_t {} = (int16_t){};",
                            w, oktmp, stmp, w, w, w, vtmp, w
                        ),
                        "el_str_lit(\"invalid integer\", 15)",
                    )
                }
                Type::I32 => {
                    let w = self.fresh_tmp("tw");
                    (
                        format!(
                            "int64_t {} = 0; bool {} = el_parse_i64({}, &{}) && {} >= INT32_MIN && {} <= INT32_MAX; int32_t {} = (int32_t){};",
                            w, oktmp, stmp, w, w, w, vtmp, w
                        ),
                        "el_str_lit(\"invalid integer\", 15)",
                    )
                }
                Type::U8 => {
                    let w = self.fresh_tmp("tw");
                    (
                        format!(
                            "uint64_t {} = 0; bool {} = el_parse_u64({}, &{}) && {} <= UINT8_MAX; uint8_t {} = (uint8_t){};",
                            w, oktmp, stmp, w, w, vtmp, w
                        ),
                        "el_str_lit(\"invalid integer\", 15)",
                    )
                }
                Type::U16 => {
                    let w = self.fresh_tmp("tw");
                    (
                        format!(
                            "uint64_t {} = 0; bool {} = el_parse_u64({}, &{}) && {} <= UINT16_MAX; uint16_t {} = (uint16_t){};",
                            w, oktmp, stmp, w, w, vtmp, w
                        ),
                        "el_str_lit(\"invalid integer\", 15)",
                    )
                }
                Type::U32 => {
                    let w = self.fresh_tmp("tw");
                    (
                        format!(
                            "uint64_t {} = 0; bool {} = el_parse_u64({}, &{}) && {} <= UINT32_MAX; uint32_t {} = (uint32_t){};",
                            w, oktmp, stmp, w, w, vtmp, w
                        ),
                        "el_str_lit(\"invalid integer\", 15)",
                    )
                }
                Type::U64 => (
                    format!(
                        "uint64_t {} = 0; bool {} = el_parse_u64({}, &{});",
                        vtmp, oktmp, stmp, vtmp
                    ),
                    "el_str_lit(\"invalid integer\", 15)",
                ),
                Type::F32 => {
                    let w = self.fresh_tmp("tw");
                    (
                        format!(
                            "double {} = 0.0; bool {} = el_parse_f64({}, &{}); float {} = (float){};",
                            w, oktmp, stmp, w, vtmp, w
                        ),
                        "el_str_lit(\"invalid float\", 13)",
                    )
                }
                Type::F64 => (
                    format!(
                        "double {} = 0.0; bool {} = el_parse_f64({}, &{});",
                        vtmp, oktmp, stmp, vtmp
                    ),
                    "el_str_lit(\"invalid float\", 13)",
                ),
                _ => (
                    format!("int64_t {} = 0; bool {} = false;", vtmp, oktmp),
                    "el_str_lit(\"invalid number\", 14)",
                ),
            };
            self.emit_line(&decl_line);
            if is_temp_owned_str(inner) {
                self.emit_line(&format!("el_str_free(&{});", stmp));
            }
            self.emit_line(&format!("if (EL_UNLIKELY(!{})) {{", oktmp));
            self.indent += 1;
            self.emit_all_scopes_cleanup();
            self.emit_line(&format!(
                "return (el_res_{}){{ .ok = false, .err = {} }};",
                ret_key, err_lit
            ));
            self.indent -= 1;
            self.emit_line("}");
            vtmp
        }
    }

    fn emit_call_expr(&mut self, callee: &Expr, args: &[Expr]) -> String {
        let fn_ty = self.infer_expr_type(callee);
        let (param_tys, ret_ty) = match fn_ty {
            Type::Fn { params, ret } => (params, *ret),
            _ => return "0".into(),
        };
        let callee_c = self.emit_expr(callee, None);
        let free_callee = matches!(
            &callee.kind,
            ExprKind::Lambda { .. }
                | ExprKind::Call { .. }
                | ExprKind::CallExpr { .. }
                | ExprKind::MethodCall { .. }
        );
        self.emit_fn_value_call(&callee_c, free_callee, &param_tys, &ret_ty, args)
    }

    fn emit_fn_value_call(
        &mut self,
        callee_c: &str,
        free_callee: bool,
        param_tys: &[Type],
        ret_ty: &Type,
        args: &[Expr],
    ) -> String {
        let fn_ty = Type::Fn {
            params: param_tys.to_vec(),
            ret: Box::new(ret_ty.clone()),
        };
        let fn_ct = self.c_type(&fn_ty);
        let fn_var = self.fresh_tmp("fnv");
        self.emit_line(&format!("{} {} = {};", fn_ct, fn_var, callee_c));

        let mut arg_strs = vec![format!("(void*){}.env", fn_var)];
        let mut post_free: Vec<(String, Type)> = Vec::new();
        for (arg, pty) in args.iter().zip(param_tys.iter()) {
            let ac = self.emit_expr(arg, Some(pty));
            if matches!(pty, Type::Fn { .. })
                && matches!(
                    arg.kind,
                    ExprKind::Lambda { .. }
                        | ExprKind::Call { .. }
                        | ExprKind::CallExpr { .. }
                        | ExprKind::MethodCall { .. }
                )
            {
                let tmp = self.fresh_tmp("larg");
                let ct = self.c_type(pty);
                self.emit_line(&format!("{} {} = {};", ct, tmp, ac));
                arg_strs.push(tmp.clone());
                post_free.push((tmp, pty.clone()));
            } else {
                arg_strs.push(ac);
            }
        }
        let call_expr = format!("{}.fn({})", fn_var, arg_strs.join(", "));
        if *ret_ty == Type::Void {
            self.emit_line(&format!("{};", call_expr));
            for (n, t) in post_free {
                self.emit_free_var(&n, &t);
            }
            if free_callee {
                self.emit_free_var(&fn_var, &fn_ty);
            }
            "/* void */".into()
        } else {
            let tmp = self.fresh_tmp("fcall");
            let ret_ct = self.c_type(ret_ty);
            self.emit_line(&format!("{} {} = {};", ret_ct, tmp, call_expr));
            for (n, t) in post_free {
                self.emit_free_var(&n, &t);
            }
            if free_callee {
                self.emit_free_var(&fn_var, &fn_ty);
            }
            tmp
        }
    }

    fn emit_struct_lit(
        &mut self,
        mod_idx: usize,
        name: &str,
        fields: &[(String, Expr)],
    ) -> String {
        let sinfo = self
            .checked
            .all_structs
            .get(&(mod_idx, name.to_string()))
            .unwrap()
            .clone();
        let mut pairs = Vec::new();
        for (fname, fexpr) in fields {
            let fty = sinfo
                .fields
                .iter()
                .find(|(n, _)| n == fname)
                .map(|(_, t)| t.clone())
                .unwrap();
            let vc = self.emit_expr(fexpr, Some(&fty));
            pairs.push((fname.clone(), vc, fexpr.clone(), fty));
        }
        let tmp = self.fresh_tmp("st");
        let cname = self.struct_c_name(mod_idx, name);
        let inits: Vec<String> = pairs
            .iter()
            .map(|(fnm, vc, _, _)| format!(".{} = {}", fnm, vc))
            .collect();
        self.emit_line(&format!("{} {} = {{ {} }};", cname, tmp, inits.join(", ")));
        for (_, _, fexpr, fty) in pairs {
            self.zero_if_moved(&fexpr, &fty);
        }
        tmp
    }

    fn emit_mut_ptr(&mut self, expr: &Expr) -> String {
        if let ExprKind::Ident(name) = &expr.kind {
            let cn = c_ident(name);
            if self.mut_params.contains(name) {
                return cn;
            }
            return format!("&{}", cn);
        }
        format!("&({})", self.emit_lvalue_expr(expr))
    }

    fn emit_addr_of(&mut self, expr: &Expr) -> String {
        match &expr.kind {
            ExprKind::Ident(name) => {
                let cn = c_ident(name);
                if self.mut_params.contains(name) {
                    cn
                } else {
                    format!("(&{})", cn)
                }
            }
            ExprKind::FieldAccess { object, field, .. } => {
                format!("(&({}.{}))", self.emit_lvalue_expr(object), field)
            }
            ExprKind::Index { object, index } => {
                let obj_ty = self.infer_expr_type(object);
                let ic = self.emit_expr(index, Some(&Type::Int));
                match obj_ty {
                    Type::Ptr(_) => {
                        let oc = self.emit_expr(object, None);
                        format!("(({}) + ({}))", oc, ic)
                    }
                    _ => {
                        let lv = self.emit_lvalue_expr(object);
                        format!("(&({}.data[{}]))", lv, ic)
                    }
                }
            }
            _ => format!("(&({}))", self.emit_lvalue_expr(expr)),
        }
    }

    fn finish(self) -> String {
        let mut res = String::new();
        res.push_str(RUNTIME_PREAMBLE);
        res.push('\n');
        res.push_str(&self.decls);
        res.push('\n');
        res.push_str(FILE_HELPERS);
        res.push('\n');
        if !self.spec_protos.is_empty() {
            res.push_str(&self.spec_protos);
            res.push('\n');
        }
        res.push_str(&self.out);
        res
    }
}

fn c_ident(name: &str) -> String {
    match name {
        "auto" | "char" | "const" | "default" | "do" | "double" | "float" | "goto"
        | "inline" | "long" | "register" | "restrict" | "short" | "signed" | "sizeof"
        | "static" | "switch" | "typedef" | "union" | "unsigned" | "void" | "volatile"
        | "_Bool" | "_Complex" | "_Imaginary" => format!("el_v_{}", name),
        _ => name.to_string(),
    }
}

fn sig_is_generic(sig: &FnSig) -> bool {
    sig.params.iter().any(|(_, _, t)| matches!(t, Type::Trait { .. }))
}

fn format_print_val_c(val_c: &str, ty: &Type, quote_str: bool, prefixes: &[String]) -> String {
    match ty {
        Type::Int => format!("printf(\"%lld\", (long long)({}));", val_c),
        Type::I8 | Type::I16 | Type::I32 => format!("printf(\"%d\", (int)({}));", val_c),
        Type::U8 | Type::U16 | Type::U32 => format!("printf(\"%u\", (unsigned int)({}));", val_c),
        Type::U64 => format!("printf(\"%llu\", (unsigned long long)({}));", val_c),
        Type::F32 | Type::F64 => format!("printf(\"%g\", (double)({}));", val_c),
        Type::Bool => format!("printf(\"%s\", ({}) ? \"true\" : \"false\");", val_c),
        Type::Str => {
            if quote_str {
                format!(
                    "printf(\"\\\"%.*s\\\"\", (int)({}).len, ({}).data ? ({}).data : \"\");",
                    val_c, val_c, val_c
                )
            } else {
                format!(
                    "printf(\"%.*s\", (int)({}).len, ({}).data ? ({}).data : \"\");",
                    val_c, val_c, val_c
                )
            }
        }
        Type::List(_)
        | Type::Array(_, _)
        | Type::Map(_, _)
        | Type::Struct { .. }
        | Type::Enum { .. } => {
            format!(
                "el_print_{}({});",
                CodegenC::mangle_type(ty, prefixes),
                val_c
            )
        }
        _ => String::new(),
    }
}

fn is_temp_owned_str(expr: &Expr) -> bool {
    matches!(
        expr.kind,
        ExprKind::Binary { op: BinOp::Add, .. } | ExprKind::Call { .. } | ExprKind::Try(_)
    ) || matches!(
        &expr.kind,
        ExprKind::MethodCall { method, .. } if method != "error"
    )
}

#[derive(Clone, Copy)]
enum MapLoopBind {
    Key,
    Value,
    KeyValue,
}

fn is_stable_map_lvalue(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Ident(_) => true,
        ExprKind::FieldAccess { object, .. } => is_stable_map_lvalue(object),
        _ => false,
    }
}

fn expr_root_name(expr: &Expr) -> Option<&str> {
    match &expr.kind {
        ExprKind::Ident(n) => Some(n.as_str()),
        ExprKind::FieldAccess { object, .. } | ExprKind::Index { object, .. } => {
            expr_root_name(object)
        }
        _ => None,
    }
}

fn expr_root_ident_is(expr: &Expr, name: &str) -> bool {
    match &expr.kind {
        ExprKind::Ident(n) => n == name,
        ExprKind::FieldAccess { object, .. } | ExprKind::Index { object, .. } => {
            expr_root_ident_is(object, name)
        }
        _ => false,
    }
}

fn target_root_ident_is(target: &AssignTarget, name: &str) -> bool {
    match target {
        AssignTarget::Var(n) => n == name,
        AssignTarget::Field { object, .. } | AssignTarget::Index { object, .. } => {
            expr_root_ident_is(object, name)
        }
    }
}

fn expr_touches_var_mutably(expr: &Expr, name: &str) -> bool {
    match &expr.kind {
        ExprKind::Unary { expr: inner, .. }
        | ExprKind::Cast { expr: inner, .. }
        | ExprKind::Ok(inner)
        | ExprKind::Err(inner)
        | ExprKind::Try(inner)
        | ExprKind::Await(inner) => expr_touches_var_mutably(inner, name),
        ExprKind::Binary { left, right, .. } | ExprKind::Range { start: left, end: right } => {
            expr_touches_var_mutably(left, name) || expr_touches_var_mutably(right, name)
        }
        ExprKind::Index { object, index } => {
            expr_touches_var_mutably(object, name) || expr_touches_var_mutably(index, name)
        }
        ExprKind::FieldAccess { object, .. } => expr_touches_var_mutably(object, name),
        ExprKind::Call { args, .. } | ExprKind::Spawn { args, .. } => args
            .iter()
            .any(|a| matches!(&a.kind, ExprKind::Ident(n) if n == name) || expr_touches_var_mutably(a, name)),
        ExprKind::CallExpr { callee, args } => {
            matches!(&callee.kind, ExprKind::Ident(n) if n == name)
                || expr_touches_var_mutably(callee, name)
                || args.iter().any(|a| {
                    matches!(&a.kind, ExprKind::Ident(n) if n == name)
                        || expr_touches_var_mutably(a, name)
                })
        }
        ExprKind::MethodCall {
            object,
            method,
            args,
            ..
        } => {
            let mutates_obj = expr_root_ident_is(object, name)
                && !matches!(method.as_str(), "len" | "contains" | "get" | "keys" | "values");
            mutates_obj
                || expr_touches_var_mutably(object, name)
                || args.iter().any(|a| {
                    matches!(&a.kind, ExprKind::Ident(n) if n == name)
                        || expr_touches_var_mutably(a, name)
                })
        }
        ExprKind::List(items) => items.iter().any(|e| {
            matches!(&e.kind, ExprKind::Ident(n) if n == name) || expr_touches_var_mutably(e, name)
        }),
        ExprKind::Map(entries) => entries.iter().any(|(k, v)| {
            expr_touches_var_mutably(k, name)
                || matches!(&v.kind, ExprKind::Ident(n) if n == name)
                || expr_touches_var_mutably(v, name)
        }),
        ExprKind::StructLit { fields, .. } | ExprKind::ModuleStructLit { fields, .. } => {
            fields.iter().any(|(_, v)| {
                matches!(&v.kind, ExprKind::Ident(n) if n == name)
                    || expr_touches_var_mutably(v, name)
            })
        }
        _ => false,
    }
}

fn stmts_touch_var_mutably(stmts: &[Stmt], name: &str) -> bool {
    for s in stmts {
        let touched = match s {
            Stmt::Let { value, .. } => {
                matches!(&value.kind, ExprKind::Ident(n) if n == name)
                    || expr_touches_var_mutably(value, name)
            }
            Stmt::Set { target, value, .. } => {
                target_root_ident_is(target, name)
                    || matches!(&value.kind, ExprKind::Ident(n) if n == name)
                    || expr_touches_var_mutably(value, name)
            }
            Stmt::Write { values, .. } => {
                values.iter().any(|v| expr_touches_var_mutably(v, name))
            }
            Stmt::If {
                cond,
                then_body,
                else_body,
                ..
            } => {
                expr_touches_var_mutably(cond, name)
                    || stmts_touch_var_mutably(then_body, name)
                    || stmts_touch_var_mutably(else_body, name)
            }
            Stmt::Match {
                expr,
                cases,
                else_body,
                ..
            } => {
                expr_touches_var_mutably(expr, name)
                    || cases.iter().any(|c| stmts_touch_var_mutably(&c.body, name))
                    || stmts_touch_var_mutably(else_body, name)
            }
            Stmt::RepeatWhile { cond, body, .. } => {
                expr_touches_var_mutably(cond, name) || stmts_touch_var_mutably(body, name)
            }
            Stmt::RepeatIn { iter, body, .. } => {
                expr_touches_var_mutably(iter, name) || stmts_touch_var_mutably(body, name)
            }
            Stmt::Return { value, .. } => value
                .as_ref()
                .map_or(false, |v| expr_touches_var_mutably(v, name)),
            Stmt::Assert { cond, msg, .. } => {
                expr_touches_var_mutably(cond, name)
                    || msg.as_ref().map_or(false, |m| expr_touches_var_mutably(m, name))
            }
            Stmt::Arena { body, .. } | Stmt::Unsafe { body, .. } => {
                stmts_touch_var_mutably(body, name)
            }
            Stmt::Expr { expr, .. } => expr_touches_var_mutably(expr, name),
            Stmt::Break { .. } | Stmt::Continue { .. } => false,
        };
        if touched {
            return true;
        }
    }
    false
}

fn body_has_continue(stmts: &[Stmt]) -> bool {
    for s in stmts {
        match s {
            Stmt::Continue { .. } => return true,
            Stmt::If {
                then_body,
                else_body,
                ..
            } => {
                if body_has_continue(then_body) || body_has_continue(else_body) {
                    return true;
                }
            }
            Stmt::Arena { body, .. } | Stmt::Unsafe { body, .. } => {
                if body_has_continue(body) {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

fn escape_c_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'\\' => out.push_str("\\\\"),
            b'"' => out.push_str("\\\""),
            b'\n' => out.push_str("\\n"),
            b'\t' => out.push_str("\\t"),
            b'\r' => out.push_str("\\r"),
            0 => out.push_str("\\0"),
            32..=126 => out.push(b as char),
            other => write!(out, "\\x{:02x}", other).unwrap(),
        }
    }
    out
}

const RUNTIME_PREAMBLE: &str = r#"#define _POSIX_C_SOURCE 200809L
#include <stdio.h>
#include <stdlib.h>
#include <stdint.h>
#include <stdbool.h>
#include <string.h>
#include <limits.h>
#include <errno.h>
#include <math.h>
#include <time.h>
#include <pthread.h>
#include <unistd.h>
#include <sys/wait.h>
#include <sys/socket.h>
#include <netinet/in.h>
#include <arpa/inet.h>
#include <netdb.h>

extern int el_argc;
extern char** el_argv;

typedef struct el_closure_env_hdr {
    int64_t rc;
    void (*free_fn)(void*);
} el_closure_env_hdr;

typedef struct {
    const char* data;
    int64_t len;
    bool owned;
} el_str;

static inline el_str el_str_lit(const char* s, int64_t len) {
    return (el_str){ .data = s, .len = len, .owned = false };
}

static inline el_str el_str_copy_c(const char* s, int64_t len) {
    char* buf = (char*)malloc((size_t)len + 1);
    if (!buf) { fprintf(stderr, "ELang runtime error: out of memory\n"); exit(1); }
    if (len > 0) memcpy(buf, s, (size_t)len);
    buf[len] = '\0';
    return (el_str){ .data = buf, .len = len, .owned = true };
}

static inline el_str el_str_concat(el_str a, el_str b) {
    int64_t total = a.len + b.len;
    char* buf = (char*)malloc((size_t)total + 1);
    if (!buf) { fprintf(stderr, "ELang runtime error: out of memory\n"); exit(1); }
    if (a.len > 0) memcpy(buf, a.data, (size_t)a.len);
    if (b.len > 0) memcpy(buf + a.len, b.data, (size_t)b.len);
    buf[total] = '\0';
    return (el_str){ .data = buf, .len = total, .owned = true };
}

static inline int64_t el_fmt_u64(uint64_t v, char* out) {
    char tmp[24];
    int n = 0;
    do {
        tmp[n++] = (char)('0' + (v % 10));
        v /= 10;
    } while (v > 0);
    for (int i = 0; i < n; i++) out[i] = tmp[n - 1 - i];
    return (int64_t)n;
}

static inline int64_t el_fmt_i64(int64_t v, char* out) {
    if (v < 0) {
        out[0] = '-';
        uint64_t uv = (uint64_t)(-(v + 1)) + 1ULL;
        return 1 + el_fmt_u64(uv, out + 1);
    }
    return el_fmt_u64((uint64_t)v, out);
}

static inline el_str el_i64_to_str(int64_t v) {
    char tmp[24];
    int64_t len = el_fmt_i64(v, tmp);
    return el_str_copy_c(tmp, len);
}

static inline el_str el_u64_to_str(uint64_t v) {
    char tmp[24];
    int64_t len = el_fmt_u64(v, tmp);
    return el_str_copy_c(tmp, len);
}

static inline bool el_str_eq(el_str a, el_str b) {
    if (a.len != b.len) return false;
    if (a.len == 0) return true;
    return memcmp(a.data, b.data, (size_t)a.len) == 0;
}

#if defined(__TINYC__)
#define EL_UNLIKELY(x) (x)
#else
#define EL_UNLIKELY(x) __builtin_expect(!!(x), 0)
#endif

static inline uint64_t el_hash_u64(uint64_t x) {
    x = (x ^ (x >> 32)) * 0x9e3779b97f4a7c15ULL;
    return x ^ (x >> 32);
}

static inline uint64_t el_hash_str(el_str s) {
    uint64_t h = 14695981039346656037ULL;
    for (int64_t i = 0; i < s.len; i++) {
        h ^= (uint8_t)s.data[i];
        h *= 1099511628211ULL;
    }
    return el_hash_u64(h);
}

static inline void el_str_free(el_str* s) {
    if (s->owned && s->data) {
        free((void*)s->data);
    }
    s->data = NULL;
    s->len = 0;
    s->owned = false;
}

static inline uint8_t el_str_get(const el_str* s, int64_t idx, int line) {
    if (idx < 0 || idx >= s->len) {
        fprintf(stderr, "ELang runtime error at line %d: string index %lld out of bounds (len %lld)\n",
                line, (long long)idx, (long long)s->len);
        exit(1);
    }
    return (uint8_t)s->data[idx];
}

typedef struct {
    uint8_t* data;
    int64_t len;
} el_bytes;

static inline uint8_t el_bytes_get(const el_bytes* b, int64_t idx, int line) {
    if (idx < 0 || idx >= b->len) {
        fprintf(stderr, "ELang runtime error at line %d: bytes index %lld out of bounds (len %lld)\n",
                line, (long long)idx, (long long)b->len);
        exit(1);
    }
    return b->data[idx];
}

static inline void el_bytes_set(el_bytes* b, int64_t idx, uint8_t val, int line) {
    if (idx < 0 || idx >= b->len) {
        fprintf(stderr, "ELang runtime error at line %d: bytes index %lld out of bounds (len %lld)\n",
                line, (long long)idx, (long long)b->len);
        exit(1);
    }
    b->data[idx] = val;
}

typedef struct el_arena_chunk {
    struct el_arena_chunk* next;
    size_t cap;
    size_t used;
    uint8_t data[];
} el_arena_chunk;

typedef struct {
    el_arena_chunk* head;
    size_t next_cap;
} el_arena;

static inline el_arena* el_arena_new_checked(int64_t cap, int line, bool auto_grow) {
    if (cap < 0) {
        fprintf(stderr, "ELang runtime error at line %d: negative arena size %lld\n",
                line, (long long)cap);
        exit(1);
    }
    size_t aligned = ((size_t)cap + 7u) & ~7u;
    if (aligned == 0) aligned = 64;
    el_arena* a = (el_arena*)malloc(sizeof(el_arena));
    el_arena_chunk* c = (el_arena_chunk*)calloc(1, sizeof(el_arena_chunk) + aligned);
    if (!a || !c) { fprintf(stderr, "ELang runtime error: out of memory\n"); exit(1); }
    c->next = NULL;
    c->cap = aligned;
    c->used = 0;
    a->head = c;
    a->next_cap = auto_grow ? (aligned < 16384 ? 16384 : aligned) : 4096;
    return a;
}

static inline el_bytes el_arena_bytes(el_arena* a, int64_t size, int line) {
    if (size < 0) {
        fprintf(stderr, "ELang runtime error at line %d: negative arena allocation size %lld\n",
                line, (long long)size);
        exit(1);
    }
    size_t aligned = ((size_t)size + 7u) & ~7u;
    el_arena_chunk* c = a->head;
    if (c->used + aligned > c->cap) {
        size_t max_chunk = 4u * 1024u * 1024u;
        size_t ncap = a->next_cap;
        if (aligned > ncap) {
            ncap = aligned;
        } else {
            size_t grown = a->next_cap * 2u;
            a->next_cap = grown > max_chunk ? max_chunk : grown;
        }
        el_arena_chunk* nc = (el_arena_chunk*)calloc(1, sizeof(el_arena_chunk) + ncap);
        if (!nc) { fprintf(stderr, "ELang runtime error: out of memory\n"); exit(1); }
        nc->next = c;
        nc->cap = ncap;
        nc->used = 0;
        a->head = nc;
        c = nc;
    }
    uint8_t* ptr = c->data + c->used;
    c->used += aligned;
    return (el_bytes){ .data = ptr, .len = size };
}

static inline void el_arena_reset(el_arena* a) {
    if (!a || !a->head) return;
    el_arena_chunk* keep = a->head;
    el_arena_chunk* extra = keep->next;
    while (extra) {
        el_arena_chunk* next = extra->next;
        free(extra);
        extra = next;
    }
    keep->next = NULL;
    if (keep->used > 0) {
        memset(keep->data, 0, keep->used);
        keep->used = 0;
    }
}

static inline void el_arena_free(el_arena* a) {
    if (!a) return;
    el_arena_chunk* c = a->head;
    while (c) {
        el_arena_chunk* next = c->next;
        free(c);
        c = next;
    }
    free(a);
}

static inline int64_t el_neg_i64(int64_t a, int line) {
    if (a == INT64_MIN) {
        fprintf(stderr, "ELang runtime error at line %d: integer overflow on negation\n", line);
        exit(1);
    }
    return -a;
}

static inline int8_t el_neg_i8(int8_t a, int line) {
    if (a == INT8_MIN) {
        fprintf(stderr, "ELang runtime error at line %d: integer overflow on negation\n", line);
        exit(1);
    }
    return (int8_t)(-a);
}

static inline int16_t el_neg_i16(int16_t a, int line) {
    if (a == INT16_MIN) {
        fprintf(stderr, "ELang runtime error at line %d: integer overflow on negation\n", line);
        exit(1);
    }
    return (int16_t)(-a);
}

static inline int32_t el_neg_i32(int32_t a, int line) {
    if (a == INT32_MIN) {
        fprintf(stderr, "ELang runtime error at line %d: integer overflow on negation\n", line);
        exit(1);
    }
    return (int32_t)(-a);
}

#if defined(__TINYC__)
static inline int64_t el_add_i64(int64_t a, int64_t b, int line) {
    if ((b > 0 && a > INT64_MAX - b) || (b < 0 && a < INT64_MIN - b)) {
        fprintf(stderr, "ELang runtime error at line %d: integer overflow on +\n", line);
        exit(1);
    }
    return a + b;
}
static inline int64_t el_sub_i64(int64_t a, int64_t b, int line) {
    if ((b < 0 && a > INT64_MAX + b) || (b > 0 && a < INT64_MIN + b)) {
        fprintf(stderr, "ELang runtime error at line %d: integer overflow on -\n", line);
        exit(1);
    }
    return a - b;
}
static inline int64_t el_mul_i64(int64_t a, int64_t b, int line) {
    bool ov = false;
    if (a != 0 && b != 0) {
        if ((a == -1 && b == INT64_MIN) || (b == -1 && a == INT64_MIN)) {
            ov = true;
        } else if (a > 0) {
            ov = (b > 0) ? (a > INT64_MAX / b) : (b < INT64_MIN / a);
        } else {
            ov = (b > 0) ? (a < INT64_MIN / b) : (a < INT64_MAX / b);
        }
    }
    if (ov) {
        fprintf(stderr, "ELang runtime error at line %d: integer overflow on *\n", line);
        exit(1);
    }
    return a * b;
}
static inline uint64_t el_add_u64(uint64_t a, uint64_t b, int line) {
    if (a > UINT64_MAX - b) {
        fprintf(stderr, "ELang runtime error at line %d: integer overflow on +\n", line);
        exit(1);
    }
    return a + b;
}
static inline uint64_t el_sub_u64(uint64_t a, uint64_t b, int line) {
    if (a < b) {
        fprintf(stderr, "ELang runtime error at line %d: integer overflow on -\n", line);
        exit(1);
    }
    return a - b;
}
static inline uint64_t el_mul_u64(uint64_t a, uint64_t b, int line) {
    if (a != 0 && b > UINT64_MAX / a) {
        fprintf(stderr, "ELang runtime error at line %d: integer overflow on *\n", line);
        exit(1);
    }
    return a * b;
}
#define EL_DEF_SCHECKED_SMALL(NAME, T, MIN_V, MAX_V) \
static inline T el_add_##NAME(T a, T b, int line) { \
    int64_t r = (int64_t)a + (int64_t)b; \
    if (r < (MIN_V) || r > (MAX_V)) { fprintf(stderr, "ELang runtime error at line %d: integer overflow on +\n", line); exit(1); } \
    return (T)r; \
} \
static inline T el_sub_##NAME(T a, T b, int line) { \
    int64_t r = (int64_t)a - (int64_t)b; \
    if (r < (MIN_V) || r > (MAX_V)) { fprintf(stderr, "ELang runtime error at line %d: integer overflow on -\n", line); exit(1); } \
    return (T)r; \
} \
static inline T el_mul_##NAME(T a, T b, int line) { \
    int64_t r = (int64_t)a * (int64_t)b; \
    if (r < (MIN_V) || r > (MAX_V)) { fprintf(stderr, "ELang runtime error at line %d: integer overflow on *\n", line); exit(1); } \
    return (T)r; \
}
#define EL_DEF_UCHECKED_SMALL(NAME, T, MAX_V) \
static inline T el_add_##NAME(T a, T b, int line) { \
    uint64_t r = (uint64_t)a + (uint64_t)b; \
    if (r > (MAX_V)) { fprintf(stderr, "ELang runtime error at line %d: integer overflow on +\n", line); exit(1); } \
    return (T)r; \
} \
static inline T el_sub_##NAME(T a, T b, int line) { \
    if (a < b) { fprintf(stderr, "ELang runtime error at line %d: integer overflow on -\n", line); exit(1); } \
    return (T)(a - b); \
} \
static inline T el_mul_##NAME(T a, T b, int line) { \
    uint64_t r = (uint64_t)a * (uint64_t)b; \
    if (r > (MAX_V)) { fprintf(stderr, "ELang runtime error at line %d: integer overflow on *\n", line); exit(1); } \
    return (T)r; \
}
EL_DEF_SCHECKED_SMALL(i8, int8_t, INT8_MIN, INT8_MAX)
EL_DEF_SCHECKED_SMALL(i16, int16_t, INT16_MIN, INT16_MAX)
EL_DEF_SCHECKED_SMALL(i32, int32_t, INT32_MIN, INT32_MAX)
EL_DEF_UCHECKED_SMALL(u8, uint8_t, UINT8_MAX)
EL_DEF_UCHECKED_SMALL(u16, uint16_t, UINT16_MAX)
EL_DEF_UCHECKED_SMALL(u32, uint32_t, UINT32_MAX)
#else
#define EL_DEF_CHECKED(NAME, T) \
static inline T el_add_##NAME(T a, T b, int line) { \
    T out; \
    if (__builtin_add_overflow(a, b, &out)) { \
        fprintf(stderr, "ELang runtime error at line %d: integer overflow on +\n", line); \
        exit(1); \
    } \
    return out; \
} \
static inline T el_sub_##NAME(T a, T b, int line) { \
    T out; \
    if (__builtin_sub_overflow(a, b, &out)) { \
        fprintf(stderr, "ELang runtime error at line %d: integer overflow on -\n", line); \
        exit(1); \
    } \
    return out; \
} \
static inline T el_mul_##NAME(T a, T b, int line) { \
    T out; \
    if (__builtin_mul_overflow(a, b, &out)) { \
        fprintf(stderr, "ELang runtime error at line %d: integer overflow on *\n", line); \
        exit(1); \
    } \
    return out; \
}
EL_DEF_CHECKED(i64, int64_t)
EL_DEF_CHECKED(i8, int8_t)
EL_DEF_CHECKED(i16, int16_t)
EL_DEF_CHECKED(i32, int32_t)
EL_DEF_CHECKED(u8, uint8_t)
EL_DEF_CHECKED(u16, uint16_t)
EL_DEF_CHECKED(u32, uint32_t)
EL_DEF_CHECKED(u64, uint64_t)
#endif

static inline int64_t el_abs_i64(int64_t a, int line) {
    if (a == INT64_MIN) {
        fprintf(stderr, "ELang runtime error at line %d: integer overflow on abs\n", line);
        exit(1);
    }
    return a < 0 ? -a : a;
}

static inline int64_t el_abs_i64_fast(int64_t a) {
    return a < 0 ? -a : a;
}

static inline int64_t el_div_i64(int64_t a, int64_t b, int line) {
    if (b == 0) {
        fprintf(stderr, "ELang runtime error at line %d: division by zero\n", line);
        exit(1);
    }
    if (a == INT64_MIN && b == -1) {
        fprintf(stderr, "ELang runtime error at line %d: integer overflow on /\n", line);
        exit(1);
    }
    return a / b;
}

static inline int64_t el_mod_i64(int64_t a, int64_t b, int line) {
    if (b == 0) {
        fprintf(stderr, "ELang runtime error at line %d: division by zero\n", line);
        exit(1);
    }
    if (a == INT64_MIN && b == -1) {
        fprintf(stderr, "ELang runtime error at line %d: integer overflow on %%\n", line);
        exit(1);
    }
    return a % b;
}

static inline int64_t el_div_i64_var(int64_t a, int64_t b, int line) {
    if (b == 0) {
        fprintf(stderr, "ELang runtime error at line %d: division by zero\n", line);
        exit(1);
    }
    if (((uint64_t)a | (uint64_t)b) <= 0xFFFFFFFFULL) {
        return (int64_t)((uint32_t)a / (uint32_t)b);
    }
    if (a == INT64_MIN && b == -1) {
        fprintf(stderr, "ELang runtime error at line %d: integer overflow on /\n", line);
        exit(1);
    }
    return a / b;
}

static inline int64_t el_mod_i64_var(int64_t a, int64_t b, int line) {
    if (b == 0) {
        fprintf(stderr, "ELang runtime error at line %d: division by zero\n", line);
        exit(1);
    }
    if (((uint64_t)a | (uint64_t)b) <= 0xFFFFFFFFULL) {
        return (int64_t)((uint32_t)a % (uint32_t)b);
    }
    if (a == INT64_MIN && b == -1) {
        fprintf(stderr, "ELang runtime error at line %d: integer overflow on %%\n", line);
        exit(1);
    }
    return a % b;
}

static inline int64_t el_div_i64_fast(int64_t a, int64_t b) {
    if (((uint64_t)a | (uint64_t)b) <= 0xFFFFFFFFULL) {
        return (int64_t)((uint32_t)a / (uint32_t)b);
    }
    return a / b;
}

static inline int64_t el_mod_i64_fast(int64_t a, int64_t b) {
    if (((uint64_t)a | (uint64_t)b) <= 0xFFFFFFFFULL) {
        return (int64_t)((uint32_t)a % (uint32_t)b);
    }
    return a % b;
}

static inline int8_t el_div_i8(int8_t a, int8_t b, int line) {
    if (b == 0) {
        fprintf(stderr, "ELang runtime error at line %d: division by zero\n", line);
        exit(1);
    }
    if (a == INT8_MIN && b == -1) {
        fprintf(stderr, "ELang runtime error at line %d: integer overflow on /\n", line);
        exit(1);
    }
    return (int8_t)(a / b);
}

static inline int8_t el_mod_i8(int8_t a, int8_t b, int line) {
    if (b == 0) {
        fprintf(stderr, "ELang runtime error at line %d: division by zero\n", line);
        exit(1);
    }
    if (a == INT8_MIN && b == -1) {
        fprintf(stderr, "ELang runtime error at line %d: integer overflow on %%\n", line);
        exit(1);
    }
    return (int8_t)(a % b);
}

static inline int16_t el_div_i16(int16_t a, int16_t b, int line) {
    if (b == 0) {
        fprintf(stderr, "ELang runtime error at line %d: division by zero\n", line);
        exit(1);
    }
    if (a == INT16_MIN && b == -1) {
        fprintf(stderr, "ELang runtime error at line %d: integer overflow on /\n", line);
        exit(1);
    }
    return (int16_t)(a / b);
}

static inline int16_t el_mod_i16(int16_t a, int16_t b, int line) {
    if (b == 0) {
        fprintf(stderr, "ELang runtime error at line %d: division by zero\n", line);
        exit(1);
    }
    if (a == INT16_MIN && b == -1) {
        fprintf(stderr, "ELang runtime error at line %d: integer overflow on %%\n", line);
        exit(1);
    }
    return (int16_t)(a % b);
}

static inline int32_t el_div_i32(int32_t a, int32_t b, int line) {
    if (b == 0) {
        fprintf(stderr, "ELang runtime error at line %d: division by zero\n", line);
        exit(1);
    }
    if (a == INT32_MIN && b == -1) {
        fprintf(stderr, "ELang runtime error at line %d: integer overflow on /\n", line);
        exit(1);
    }
    return a / b;
}

static inline int32_t el_mod_i32(int32_t a, int32_t b, int line) {
    if (b == 0) {
        fprintf(stderr, "ELang runtime error at line %d: division by zero\n", line);
        exit(1);
    }
    if (a == INT32_MIN && b == -1) {
        fprintf(stderr, "ELang runtime error at line %d: integer overflow on %%\n", line);
        exit(1);
    }
    return a % b;
}

#define EL_DEF_UDIV(NAME, T) \
static inline T el_div_##NAME(T a, T b, int line) { \
    if (b == 0) { \
        fprintf(stderr, "ELang runtime error at line %d: division by zero\n", line); \
        exit(1); \
    } \
    return (T)(a / b); \
} \
static inline T el_mod_##NAME(T a, T b, int line) { \
    if (b == 0) { \
        fprintf(stderr, "ELang runtime error at line %d: division by zero\n", line); \
        exit(1); \
    } \
    return (T)(a % b); \
}

EL_DEF_UDIV(u8, uint8_t)
EL_DEF_UDIV(u16, uint16_t)
EL_DEF_UDIV(u32, uint32_t)
EL_DEF_UDIV(u64, uint64_t)

#define EL_DEF_SHIFT(NAME, T, UT, BITS) \
static inline T el_shl_##NAME(T a, T b, int line) { \
    if ((int64_t)b < 0 || (uint64_t)b >= BITS) { \
        fprintf(stderr, "ELang runtime error at line %d: invalid << shift amount\n", line); \
        exit(1); \
    } \
    return (T)((UT)a << (unsigned)b); \
} \
static inline T el_shr_##NAME(T a, T b, int line) { \
    if ((int64_t)b < 0 || (uint64_t)b >= BITS) { \
        fprintf(stderr, "ELang runtime error at line %d: invalid >> shift amount\n", line); \
        exit(1); \
    } \
    return (T)(a >> (unsigned)b); \
}

#define EL_DEF_USHIFT(NAME, T, BITS) \
static inline T el_shl_##NAME(T a, T b, int line) { \
    if ((uint64_t)b >= BITS) { \
        fprintf(stderr, "ELang runtime error at line %d: invalid << shift amount\n", line); \
        exit(1); \
    } \
    return (T)(a << (unsigned)b); \
} \
static inline T el_shr_##NAME(T a, T b, int line) { \
    if ((uint64_t)b >= BITS) { \
        fprintf(stderr, "ELang runtime error at line %d: invalid >> shift amount\n", line); \
        exit(1); \
    } \
    return (T)(a >> (unsigned)b); \
}

EL_DEF_SHIFT(i64, int64_t, uint64_t, 64)
EL_DEF_SHIFT(i8, int8_t, uint8_t, 8)
EL_DEF_SHIFT(i16, int16_t, uint16_t, 16)
EL_DEF_SHIFT(i32, int32_t, uint32_t, 32)
EL_DEF_USHIFT(u8, uint8_t, 8)
EL_DEF_USHIFT(u16, uint16_t, 16)
EL_DEF_USHIFT(u32, uint32_t, 32)
EL_DEF_USHIFT(u64, uint64_t, 64)

static inline bool el_parse_i64(el_str s, int64_t* out) {
    if (!s.data || s.len == 0) return false;
    const char* p = s.data;
    const char* end = s.data + s.len;
    while (p < end && (*p == ' ' || *p == '\t')) p++;
    if (p == end) return false;
    errno = 0;
    char* ep = NULL;
    long long val = strtoll(p, &ep, 10);
    if (errno == ERANGE || ep == p) return false;
    while (ep < end && (*ep == ' ' || *ep == '\t')) ep++;
    if (ep != end) return false;
    *out = (int64_t)val;
    return true;
}

static inline bool el_parse_u64(el_str s, uint64_t* out) {
    if (!s.data || s.len == 0) return false;
    const char* p = s.data;
    const char* end = s.data + s.len;
    while (p < end && (*p == ' ' || *p == '\t')) p++;
    if (p == end || *p == '-') return false;
    errno = 0;
    char* ep = NULL;
    unsigned long long val = strtoull(p, &ep, 10);
    if (errno == ERANGE || ep == p) return false;
    while (ep < end && (*ep == ' ' || *ep == '\t')) ep++;
    if (ep != end) return false;
    *out = (uint64_t)val;
    return true;
}

static inline bool el_parse_f64(el_str s, double* out) {
    if (!s.data || s.len == 0) return false;
    const char* p = s.data;
    const char* end = s.data + s.len;
    while (p < end && (*p == ' ' || *p == '\t')) p++;
    if (p == end) return false;
    errno = 0;
    char* ep = NULL;
    double val = strtod(p, &ep);
    if (errno == ERANGE || ep == p) return false;
    while (ep < end && (*ep == ' ' || *ep == '\t')) ep++;
    if (ep != end) return false;
    *out = val;
    return true;
}
"#;

const FILE_HELPERS: &str = r#"static inline el_res_str el_read_file(el_str path) {
    char* cpath = (char*)malloc((size_t)path.len + 1);
    if (!cpath) return (el_res_str){ .ok = false, .value = {0}, .err = el_str_lit("out of memory", 13) };
    memcpy(cpath, path.data, (size_t)path.len);
    cpath[path.len] = '\0';
    FILE* f = fopen(cpath, "rb");
    free(cpath);
    if (!f) {
        const char* msg = strerror(errno);
        return (el_res_str){ .ok = false, .value = {0}, .err = el_str_copy_c(msg, (int64_t)strlen(msg)) };
    }
    fseek(f, 0, SEEK_END);
    long sz = ftell(f);
    fseek(f, 0, SEEK_SET);
    char* buf = (char*)malloc((size_t)sz + 1);
    if (!buf) {
        fclose(f);
        return (el_res_str){ .ok = false, .value = {0}, .err = el_str_lit("out of memory", 13) };
    }
    size_t n = fread(buf, 1, (size_t)sz, f);
    fclose(f);
    buf[n] = '\0';
    return (el_res_str){ .ok = true, .value = (el_str){ .data = buf, .len = (int64_t)n, .owned = true }, .err = {0} };
}

static inline el_res_bool el_write_file(el_str path, el_str content) {
    char* cpath = (char*)malloc((size_t)path.len + 1);
    if (!cpath) return (el_res_bool){ .ok = false, .value = false, .err = el_str_lit("out of memory", 13) };
    memcpy(cpath, path.data, (size_t)path.len);
    cpath[path.len] = '\0';
    FILE* f = fopen(cpath, "wb");
    free(cpath);
    if (!f) {
        const char* msg = strerror(errno);
        return (el_res_bool){ .ok = false, .value = false, .err = el_str_copy_c(msg, (int64_t)strlen(msg)) };
    }
    size_t n = fwrite(content.data, 1, (size_t)content.len, f);
    int err_no = errno;
    fclose(f);
    if (n != (size_t)content.len) {
        const char* msg = strerror(err_no);
        return (el_res_bool){ .ok = false, .value = false, .err = el_str_copy_c(msg, (int64_t)strlen(msg)) };
    }
    return (el_res_bool){ .ok = true, .value = true, .err = {0} };
}

static inline el_res_str el_read_line_raw(bool has_prompt, el_str prompt) {
    if (has_prompt) {
        printf("%.*s", (int)prompt.len, prompt.data ? prompt.data : "");
        fflush(stdout);
    }
    char* line = NULL;
    size_t cap = 0;
    ssize_t n = getline(&line, &cap, stdin);
    if (n < 0) {
        free(line);
        return (el_res_str){ .ok = false, .value = {0}, .err = el_str_lit("end of input", 12) };
    }
    while (n > 0 && (line[n - 1] == '\n' || line[n - 1] == '\r')) {
        n--;
    }
    line[n] = '\0';
    return (el_res_str){ .ok = true, .value = (el_str){ .data = line, .len = (int64_t)n, .owned = true }, .err = {0} };
}

static inline el_str el_ask_str(bool has_prompt, el_str prompt, int line) {
    el_res_str r = el_read_line_raw(has_prompt, prompt);
    if (!r.ok) {
        fprintf(stderr, "ELang runtime error at line %d: ask failed: %.*s\n", line, (int)r.err.len, r.err.data ? r.err.data : "");
        exit(1);
    }
    return r.value;
}

static inline int64_t el_ask_i64(bool has_prompt, el_str prompt, int line) {
    el_str s = el_ask_str(has_prompt, prompt, line);
    int64_t v = 0;
    bool ok = el_parse_i64(s, &v);
    el_str_free(&s);
    if (!ok) { fprintf(stderr, "ELang runtime error at line %d: ask expected integer\n", line); exit(1); }
    return v;
}

static inline int8_t el_ask_i8(bool has_prompt, el_str prompt, int line) {
    el_str s = el_ask_str(has_prompt, prompt, line);
    int64_t v = 0;
    bool ok = el_parse_i64(s, &v) && v >= INT8_MIN && v <= INT8_MAX;
    el_str_free(&s);
    if (!ok) { fprintf(stderr, "ELang runtime error at line %d: ask expected i8\n", line); exit(1); }
    return (int8_t)v;
}

static inline int16_t el_ask_i16(bool has_prompt, el_str prompt, int line) {
    el_str s = el_ask_str(has_prompt, prompt, line);
    int64_t v = 0;
    bool ok = el_parse_i64(s, &v) && v >= INT16_MIN && v <= INT16_MAX;
    el_str_free(&s);
    if (!ok) { fprintf(stderr, "ELang runtime error at line %d: ask expected i16\n", line); exit(1); }
    return (int16_t)v;
}

static inline int32_t el_ask_i32(bool has_prompt, el_str prompt, int line) {
    el_str s = el_ask_str(has_prompt, prompt, line);
    int64_t v = 0;
    bool ok = el_parse_i64(s, &v) && v >= INT32_MIN && v <= INT32_MAX;
    el_str_free(&s);
    if (!ok) { fprintf(stderr, "ELang runtime error at line %d: ask expected i32\n", line); exit(1); }
    return (int32_t)v;
}

static inline uint8_t el_ask_u8(bool has_prompt, el_str prompt, int line) {
    el_str s = el_ask_str(has_prompt, prompt, line);
    uint64_t v = 0;
    bool ok = el_parse_u64(s, &v) && v <= UINT8_MAX;
    el_str_free(&s);
    if (!ok) { fprintf(stderr, "ELang runtime error at line %d: ask expected u8\n", line); exit(1); }
    return (uint8_t)v;
}

static inline uint16_t el_ask_u16(bool has_prompt, el_str prompt, int line) {
    el_str s = el_ask_str(has_prompt, prompt, line);
    uint64_t v = 0;
    bool ok = el_parse_u64(s, &v) && v <= UINT16_MAX;
    el_str_free(&s);
    if (!ok) { fprintf(stderr, "ELang runtime error at line %d: ask expected u16\n", line); exit(1); }
    return (uint16_t)v;
}

static inline uint32_t el_ask_u32(bool has_prompt, el_str prompt, int line) {
    el_str s = el_ask_str(has_prompt, prompt, line);
    uint64_t v = 0;
    bool ok = el_parse_u64(s, &v) && v <= UINT32_MAX;
    el_str_free(&s);
    if (!ok) { fprintf(stderr, "ELang runtime error at line %d: ask expected u32\n", line); exit(1); }
    return (uint32_t)v;
}

static inline uint64_t el_ask_u64(bool has_prompt, el_str prompt, int line) {
    el_str s = el_ask_str(has_prompt, prompt, line);
    uint64_t v = 0;
    bool ok = el_parse_u64(s, &v);
    el_str_free(&s);
    if (!ok) { fprintf(stderr, "ELang runtime error at line %d: ask expected u64\n", line); exit(1); }
    return v;
}

static inline float el_ask_f32(bool has_prompt, el_str prompt, int line) {
    el_str s = el_ask_str(has_prompt, prompt, line);
    double v = 0.0;
    bool ok = el_parse_f64(s, &v);
    el_str_free(&s);
    if (!ok) { fprintf(stderr, "ELang runtime error at line %d: ask expected f32\n", line); exit(1); }
    return (float)v;
}

static inline double el_ask_f64(bool has_prompt, el_str prompt, int line) {
    el_str s = el_ask_str(has_prompt, prompt, line);
    double v = 0.0;
    bool ok = el_parse_f64(s, &v);
    el_str_free(&s);
    if (!ok) { fprintf(stderr, "ELang runtime error at line %d: ask expected f64\n", line); exit(1); }
    return v;
}

static inline el_str el_str_trim(el_str s) {
    int64_t start = 0;
    int64_t end = s.len;
    while (start < end && (s.data[start] == ' ' || s.data[start] == '\t' || s.data[start] == '\n' || s.data[start] == '\r')) start++;
    while (end > start && (s.data[end - 1] == ' ' || s.data[end - 1] == '\t' || s.data[end - 1] == '\n' || s.data[end - 1] == '\r')) end--;
    return el_str_copy_c(s.data + start, end - start);
}

static inline bool el_str_contains(el_str s, el_str sub) {
    if (sub.len == 0) return true;
    if (sub.len > s.len) return false;
    for (int64_t i = 0; i <= s.len - sub.len; i++) {
        if (memcmp(s.data + i, sub.data, (size_t)sub.len) == 0) return true;
    }
    return false;
}

static inline bool el_str_starts_with(el_str s, el_str prefix) {
    if (prefix.len > s.len) return false;
    if (prefix.len == 0) return true;
    return memcmp(s.data, prefix.data, (size_t)prefix.len) == 0;
}

static inline bool el_str_ends_with(el_str s, el_str suffix) {
    if (suffix.len > s.len) return false;
    if (suffix.len == 0) return true;
    return memcmp(s.data + s.len - suffix.len, suffix.data, (size_t)suffix.len) == 0;
}

static inline el_str el_str_slice(el_str s, int64_t start, int64_t end, int line) {
    if (start < 0 || end < start || end > s.len) {
        fprintf(stderr, "ELang runtime error at line %d: slice [%lld..%lld] out of bounds (len %lld)\n",
                line, (long long)start, (long long)end, (long long)s.len);
        exit(1);
    }
    return el_str_copy_c(s.data + start, end - start);
}

static inline el_res_str el_env(el_str name) {
    char* cname = (char*)malloc((size_t)name.len + 1);
    if (!cname) return (el_res_str){ .ok = false, .value = {0}, .err = el_str_lit("out of memory", 13) };
    if (name.len > 0) memcpy(cname, name.data, (size_t)name.len);
    cname[name.len] = '\0';
    const char* val = getenv(cname);
    free(cname);
    if (!val) {
        return (el_res_str){ .ok = false, .value = {0}, .err = el_str_lit("environment variable not found", 30) };
    }
    return (el_res_str){ .ok = true, .value = el_str_copy_c(val, (int64_t)strlen(val)), .err = {0} };
}

static inline void el_exit(int64_t code) {
    exit((int)code);
}

static inline void el_sleep_ms(int64_t ms) {
    if (ms <= 0) return;
    struct timespec ts;
    ts.tv_sec = ms / 1000;
    ts.tv_nsec = (ms % 1000) * 1000000L;
    nanosleep(&ts, NULL);
}

static inline el_res_int el_tcp_listen(el_str host, int64_t port) {
    int fd = socket(AF_INET, SOCK_STREAM, 0);
    if (fd < 0) {
        const char* msg = strerror(errno);
        return (el_res_int){ .ok = false, .value = 0, .err = el_str_copy_c(msg, (int64_t)strlen(msg)) };
    }
    int yes = 1;
    setsockopt(fd, SOL_SOCKET, SO_REUSEADDR, &yes, sizeof(yes));
    struct sockaddr_in addr;
    memset(&addr, 0, sizeof(addr));
    addr.sin_family = AF_INET;
    addr.sin_port = htons((uint16_t)port);
    if (host.len == 0) {
        addr.sin_addr.s_addr = htonl(INADDR_ANY);
    } else {
        char chost[256];
        size_t n = (size_t)host.len < sizeof(chost) - 1 ? (size_t)host.len : sizeof(chost) - 1;
        memcpy(chost, host.data, n);
        chost[n] = '\0';
        if (strcmp(chost, "0.0.0.0") == 0) {
            addr.sin_addr.s_addr = htonl(INADDR_ANY);
        } else if (inet_pton(AF_INET, chost, &addr.sin_addr) != 1) {
            close(fd);
            return (el_res_int){ .ok = false, .value = 0, .err = el_str_lit("invalid listen host", 19) };
        }
    }
    if (bind(fd, (struct sockaddr*)&addr, sizeof(addr)) != 0 || listen(fd, 128) != 0) {
        const char* msg = strerror(errno);
        close(fd);
        return (el_res_int){ .ok = false, .value = 0, .err = el_str_copy_c(msg, (int64_t)strlen(msg)) };
    }
    return (el_res_int){ .ok = true, .value = (int64_t)fd, .err = {0} };
}

static inline el_res_int el_tcp_local_port(int64_t fd) {
    struct sockaddr_in addr;
    socklen_t len = sizeof(addr);
    if (getsockname((int)fd, (struct sockaddr*)&addr, &len) != 0) {
        const char* msg = strerror(errno);
        return (el_res_int){ .ok = false, .value = 0, .err = el_str_copy_c(msg, (int64_t)strlen(msg)) };
    }
    return (el_res_int){ .ok = true, .value = (int64_t)ntohs(addr.sin_port), .err = {0} };
}

static inline el_res_int el_tcp_accept(int64_t fd) {
    int cfd = accept((int)fd, NULL, NULL);
    if (cfd < 0) {
        const char* msg = strerror(errno);
        return (el_res_int){ .ok = false, .value = 0, .err = el_str_copy_c(msg, (int64_t)strlen(msg)) };
    }
    return (el_res_int){ .ok = true, .value = (int64_t)cfd, .err = {0} };
}

static inline el_res_int el_tcp_connect(el_str host, int64_t port) {
    char* chost = (char*)malloc((size_t)host.len + 1);
    if (!chost) return (el_res_int){ .ok = false, .value = 0, .err = el_str_lit("out of memory", 13) };
    if (host.len > 0) memcpy(chost, host.data, (size_t)host.len);
    chost[host.len] = '\0';
    char pbuf[32];
    snprintf(pbuf, sizeof(pbuf), "%lld", (long long)port);
    struct addrinfo hints, *res = NULL, *p = NULL;
    memset(&hints, 0, sizeof(hints));
    hints.ai_family = AF_UNSPEC;
    hints.ai_socktype = SOCK_STREAM;
    int rc = getaddrinfo(chost, pbuf, &hints, &res);
    free(chost);
    if (rc != 0) {
        const char* msg = gai_strerror(rc);
        return (el_res_int){ .ok = false, .value = 0, .err = el_str_copy_c(msg, (int64_t)strlen(msg)) };
    }
    int fd = -1;
    int last_err = 0;
    for (p = res; p != NULL; p = p->ai_next) {
        fd = socket(p->ai_family, p->ai_socktype, p->ai_protocol);
        if (fd < 0) { last_err = errno; continue; }
        if (connect(fd, p->ai_addr, p->ai_addrlen) == 0) break;
        last_err = errno;
        close(fd);
        fd = -1;
    }
    freeaddrinfo(res);
    if (fd < 0) {
        const char* msg = strerror(last_err ? last_err : ECONNREFUSED);
        return (el_res_int){ .ok = false, .value = 0, .err = el_str_copy_c(msg, (int64_t)strlen(msg)) };
    }
    return (el_res_int){ .ok = true, .value = (int64_t)fd, .err = {0} };
}

static inline el_res_int el_tcp_send(int64_t fd, el_str data) {
    int64_t sent = 0;
    while (sent < data.len) {
        ssize_t n = send((int)fd, data.data + sent, (size_t)(data.len - sent), 0);
        if (n <= 0) {
            const char* msg = strerror(errno);
            return (el_res_int){ .ok = false, .value = 0, .err = el_str_copy_c(msg, (int64_t)strlen(msg)) };
        }
        sent += (int64_t)n;
    }
    return (el_res_int){ .ok = true, .value = sent, .err = {0} };
}

static inline el_res_str el_tcp_recv(int64_t fd, int64_t max_bytes) {
    if (max_bytes <= 0) {
        return (el_res_str){ .ok = false, .value = {0}, .err = el_str_lit("max_bytes must be > 0", 21) };
    }
    char* buf = (char*)malloc((size_t)max_bytes + 1);
    if (!buf) return (el_res_str){ .ok = false, .value = {0}, .err = el_str_lit("out of memory", 13) };
    ssize_t n = recv((int)fd, buf, (size_t)max_bytes, 0);
    if (n < 0) {
        const char* msg = strerror(errno);
        free(buf);
        return (el_res_str){ .ok = false, .value = {0}, .err = el_str_copy_c(msg, (int64_t)strlen(msg)) };
    }
    buf[n] = '\0';
    return (el_res_str){ .ok = true, .value = (el_str){ .data = buf, .len = (int64_t)n, .owned = true }, .err = {0} };
}

static inline void el_tcp_close(int64_t fd) {
    if (fd >= 0) close((int)fd);
}
"#;
