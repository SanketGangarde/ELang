use std::collections::HashMap;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Type {
    Int,
    I8,
    I16,
    I32,
    U8,
    U16,
    U32,
    U64,
    F32,
    F64,
    Bool,
    Str,
    List(Box<Type>),
    Array(Box<Type>, usize),
    Map(Box<Type>, Box<Type>),
    Ptr(Box<Type>),
    Thread(Box<Type>),
    Future(Box<Type>),
    Chan(Box<Type>),
    Mutex(Box<Type>),
    RwLock(Box<Type>),
    Result(Box<Type>),
    Struct { module_idx: usize, name: String },
    Enum { module_idx: usize, name: String },
    Trait { module_idx: usize, name: String },
    Fn {
        params: Vec<Type>,
        ret: Box<Type>,
    },
    Arena,
    Bytes,
    Range,
    Void,
}

impl Type {
    pub fn is_integer(&self) -> bool {
        matches!(
            self,
            Type::Int
                | Type::I8
                | Type::I16
                | Type::I32
                | Type::U8
                | Type::U16
                | Type::U32
                | Type::U64
        )
    }

    pub fn is_float(&self) -> bool {
        matches!(self, Type::F32 | Type::F64)
    }

    pub fn is_numeric(&self) -> bool {
        self.is_integer() || self.is_float()
    }

    pub fn is_thread_shared(&self) -> bool {
        matches!(self, Type::Chan(_) | Type::Mutex(_) | Type::RwLock(_))
    }

    pub fn is_owned(
        &self,
        structs: &HashMap<(usize, String), StructInfo>,
        enums: &HashMap<(usize, String), EnumInfo>,
    ) -> bool {
        match self {
            Type::Str
            | Type::List(_)
            | Type::Map(_, _)
            | Type::Thread(_)
            | Type::Future(_)
            | Type::Chan(_)
            | Type::Mutex(_)
            | Type::RwLock(_)
            | Type::Result(_)
            | Type::Fn { .. } => true,
            Type::Array(inner, _) => inner.is_owned(structs, enums),
            Type::Struct { module_idx, name } => structs
                .get(&(*module_idx, name.clone()))
                .map(|s| s.fields.iter().any(|(_, t)| t.is_owned(structs, enums)))
                .unwrap_or(false),
            Type::Enum { module_idx, name } => enums
                .get(&(*module_idx, name.clone()))
                .map(|e| {
                    e.variants
                        .iter()
                        .any(|v| v.fields.iter().any(|(_, t)| t.is_owned(structs, enums)))
                })
                .unwrap_or(false),
            _ => false,
        }
    }

    pub fn has_mutable_heap_ref(
        &self,
        structs: &HashMap<(usize, String), StructInfo>,
        enums: &HashMap<(usize, String), EnumInfo>,
    ) -> bool {
        match self {
            Type::Map(_, _)
            | Type::List(_)
            | Type::Bytes
            | Type::Arena
            | Type::Thread(_)
            | Type::Future(_)
            | Type::Fn { .. } => true,
            Type::Array(inner, _) | Type::Result(inner) => {
                inner.has_mutable_heap_ref(structs, enums)
            }
            Type::Struct { module_idx, name } => structs
                .get(&(*module_idx, name.clone()))
                .map(|s| {
                    s.fields
                        .iter()
                        .any(|(_, t)| t.has_mutable_heap_ref(structs, enums))
                })
                .unwrap_or(false),
            Type::Enum { module_idx, name } => enums
                .get(&(*module_idx, name.clone()))
                .map(|e| {
                    e.variants.iter().any(|v| {
                        v.fields
                            .iter()
                            .any(|(_, t)| t.has_mutable_heap_ref(structs, enums))
                    })
                })
                .unwrap_or(false),
            _ => false,
        }
    }

    pub fn display_name(&self) -> String {
        match self {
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
            Type::List(inner) => format!("list[{}]", inner.display_name()),
            Type::Array(inner, len) => format!("array[{}, {}]", inner.display_name(), len),
            Type::Map(k, v) => format!("map[{}, {}]", k.display_name(), v.display_name()),
            Type::Ptr(inner) => format!("ptr[{}]", inner.display_name()),
            Type::Thread(inner) => format!("Thread[{}]", inner.display_name()),
            Type::Future(inner) => format!("Future[{}]", inner.display_name()),
            Type::Chan(inner) => format!("Chan[{}]", inner.display_name()),
            Type::Mutex(inner) => format!("Mutex[{}]", inner.display_name()),
            Type::RwLock(inner) => format!("RwLock[{}]", inner.display_name()),
            Type::Result(inner) => format!("Result[{}]", inner.display_name()),
            Type::Struct { name, .. }
            | Type::Enum { name, .. }
            | Type::Trait { name, .. } => name.clone(),
            Type::Fn { params, ret } => {
                let pstr: Vec<String> = params.iter().map(|p| p.display_name()).collect();
                if **ret == Type::Void {
                    format!("fn({})", pstr.join(", "))
                } else {
                    format!("fn({}) -> {}", pstr.join(", "), ret.display_name())
                }
            }
            Type::Arena => "arena".into(),
            Type::Bytes => "bytes".into(),
            Type::Range => "range".into(),
            Type::Void => "void".into(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct MethodSig {
    pub name: String,
    pub self_mode: crate::ast::ParamMode,
    pub params: Vec<(String, crate::ast::ParamMode, Type)>,
    pub return_type: Type,
}

#[derive(Debug, Clone)]
pub struct StructInfo {
    pub module_idx: usize,
    pub name: String,
    pub traits: Vec<(usize, String)>,
    pub fields: Vec<(String, Type)>,
    pub methods: Vec<MethodSig>,
}

#[derive(Debug, Clone)]
pub struct TraitInfo {
    pub module_idx: usize,
    pub name: String,
    pub methods: Vec<MethodSig>,
}

#[derive(Debug, Clone)]
pub struct EnumVariantInfo {
    pub name: String,
    pub fields: Vec<(String, Type)>,
}

#[derive(Debug, Clone)]
pub struct EnumInfo {
    pub module_idx: usize,
    pub name: String,
    pub variants: Vec<EnumVariantInfo>,
}

#[derive(Debug, Clone)]
pub struct FnSig {
    pub module_idx: usize,
    pub name: String,
    pub params: Vec<(String, crate::ast::ParamMode, Type)>,
    pub return_type: Type,
    pub is_extern: bool,
    pub is_async: bool,
}
