use crate::token::Span;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParamMode {
    Read,
    Mut,
    Take,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TypeExpr {
    Named(String),
    Qualified {
        module: String,
        name: String,
    },
    Generic {
        module: Option<String>,
        name: String,
        args: Vec<TypeExpr>,
    },
    Resolved(crate::types::Type),
    List(Box<TypeExpr>),
    Array(Box<TypeExpr>, usize),
    Map(Box<TypeExpr>, Box<TypeExpr>),
    Ptr(Box<TypeExpr>),
    Thread(Box<TypeExpr>),
    Future(Box<TypeExpr>),
    Chan(Box<TypeExpr>),
    Mutex(Box<TypeExpr>),
    RwLock(Box<TypeExpr>),
    Result(Box<TypeExpr>),
    Fn {
        params: Vec<TypeExpr>,
        ret: Option<Box<TypeExpr>>,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct LambdaParam {
    pub name: String,
    pub mode: ParamMode,
    pub ty: Option<TypeExpr>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Param {
    pub name: String,
    pub mode: ParamMode,
    pub ty: TypeExpr,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FieldDecl {
    pub name: String,
    pub ty: TypeExpr,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FnDecl {
    pub name: String,
    pub type_params: Vec<String>,
    pub params: Vec<Param>,
    pub return_type: Option<TypeExpr>,
    pub body: Vec<Stmt>,
    pub is_async: bool,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ExternFnDecl {
    pub name: String,
    pub params: Vec<Param>,
    pub return_type: Option<TypeExpr>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MethodDecl {
    pub name: String,
    pub self_mode: ParamMode,
    pub self_span: Span,
    pub params: Vec<Param>,
    pub return_type: Option<TypeExpr>,
    pub body: Vec<Stmt>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TraitMethodSig {
    pub name: String,
    pub self_mode: ParamMode,
    pub params: Vec<Param>,
    pub return_type: Option<TypeExpr>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TraitDecl {
    pub name: String,
    pub methods: Vec<TraitMethodSig>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct StructDecl {
    pub name: String,
    pub type_params: Vec<String>,
    pub traits: Vec<(TypeExpr, Span)>,
    pub fields: Vec<FieldDecl>,
    pub methods: Vec<MethodDecl>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct EnumVariantDecl {
    pub name: String,
    pub fields: Vec<FieldDecl>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct EnumDecl {
    pub name: String,
    pub type_params: Vec<String>,
    pub variants: Vec<EnumVariantDecl>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct UseDecl {
    pub path: String,
    pub alias: String,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TestDecl {
    pub name: String,
    pub body: Vec<Stmt>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub enum TopItem {
    Use(UseDecl),
    Fn(FnDecl),
    ExternFn(ExternFnDecl),
    Struct(StructDecl),
    Enum(EnumDecl),
    Trait(TraitDecl),
    Test(TestDecl),
    Stmt(Stmt),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Program {
    pub items: Vec<TopItem>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum AssignTarget {
    Var(String),
    Field { object: Expr, field: String },
    Index { object: Expr, index: Expr },
}

#[derive(Debug, Clone, PartialEq)]
pub struct MatchCase {
    pub module: Option<String>,
    pub enum_name: String,
    pub type_args: Vec<TypeExpr>,
    pub variant: String,
    pub bindings: Vec<(String, Span)>,
    pub body: Vec<Stmt>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Stmt {
    Let {
        name: String,
        ty: Option<TypeExpr>,
        value: Expr,
        span: Span,
    },
    Set {
        target: AssignTarget,
        value: Expr,
        span: Span,
    },
    Write {
        values: Vec<Expr>,
        newline: bool,
        span: Span,
    },
    If {
        cond: Expr,
        then_body: Vec<Stmt>,
        else_body: Vec<Stmt>,
        span: Span,
    },
    Match {
        expr: Expr,
        cases: Vec<MatchCase>,
        else_body: Vec<Stmt>,
        span: Span,
    },
    RepeatWhile {
        cond: Expr,
        body: Vec<Stmt>,
        span: Span,
    },
    RepeatIn {
        var: String,
        val_var: Option<String>,
        iter: Expr,
        body: Vec<Stmt>,
        span: Span,
    },
    Return {
        value: Option<Expr>,
        span: Span,
    },
    Break {
        span: Span,
    },
    Continue {
        span: Span,
    },
    Arena {
        name: String,
        size: Option<Expr>,
        body: Vec<Stmt>,
        span: Span,
    },
    Assert {
        cond: Expr,
        msg: Option<Expr>,
        span: Span,
    },
    Unsafe {
        body: Vec<Stmt>,
        span: Span,
    },
    Expr {
        expr: Expr,
        span: Span,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    BitAnd,
    BitOr,
    BitXor,
    Shl,
    Shr,
    Eq,
    NotEq,
    Lt,
    LtEq,
    Gt,
    GtEq,
    And,
    Or,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnOp {
    Neg,
    Not,
    BitNot,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Expr {
    pub kind: ExprKind,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ExprKind {
    Int(i64),
    Float(f64),
    Str(String),
    Bool(bool),
    Ident(String),
    List(Vec<Expr>),
    Map(Vec<(Expr, Expr)>),
    Range {
        start: Box<Expr>,
        end: Box<Expr>,
    },
    Unary {
        op: UnOp,
        expr: Box<Expr>,
    },
    Binary {
        op: BinOp,
        left: Box<Expr>,
        right: Box<Expr>,
    },
    Call {
        callee: String,
        type_args: Vec<TypeExpr>,
        args: Vec<Expr>,
    },
    CallExpr {
        callee: Box<Expr>,
        args: Vec<Expr>,
    },
    Lambda {
        params: Vec<LambdaParam>,
        body: Vec<Stmt>,
        is_expr_body: bool,
        span: Span,
    },
    MethodCall {
        object: Box<Expr>,
        method: String,
        type_args: Vec<TypeExpr>,
        args: Vec<Expr>,
    },
    StructLit {
        name: String,
        type_args: Vec<TypeExpr>,
        fields: Vec<(String, Expr)>,
    },
    ModuleStructLit {
        module: String,
        name: String,
        type_args: Vec<TypeExpr>,
        fields: Vec<(String, Expr)>,
    },
    FieldAccess {
        object: Box<Expr>,
        field: String,
        type_args: Vec<TypeExpr>,
    },
    GenericRef {
        name: String,
        type_args: Vec<TypeExpr>,
    },
    Index {
        object: Box<Expr>,
        index: Box<Expr>,
    },
    Cast {
        expr: Box<Expr>,
        ty: TypeExpr,
    },
    Ok(Box<Expr>),
    Err(Box<Expr>),
    Try(Box<Expr>),
    Await(Box<Expr>),
    Spawn {
        module: Option<String>,
        callee: String,
        type_args: Vec<TypeExpr>,
        args: Vec<Expr>,
    },
}
