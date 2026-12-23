#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    pub line: usize,
    pub col: usize,
}

impl Span {
    pub fn new(line: usize, col: usize) -> Self {
        Self { line, col }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum TokenKind {
    // Literals
    Int(i64),
    Float(f64),
    Str(String),
    Ident(String),

    // Keywords
    Let,
    Set,
    Write,
    Writeln,
    If,
    Else,
    Repeat,
    In,
    Break,
    Continue,
    Fn,
    Async,
    Await,
    Return,
    Struct,
    Enum,
    Trait,
    Test,
    Assert,
    With,
    Spawn,
    Match,
    Case,
    Arena,
    Unsafe,
    Extern,
    Use,
    End,
    True,
    False,
    Mut,
    Take,
    Read,
    And,
    Or,
    Not,
    As,
    Ok,
    Err,

    // Symbols & Operators
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    Amp,     // &
    Pipe,    // |
    Caret,   // ^
    Tilde,   // ~
    Shl,     // <<
    Shr,     // >>
    Eq,
    EqEq,
    NotEq,
    Lt,
    LtEq,
    Gt,
    GtEq,
    Arrow,   // ->
    FatArrow,// =>
    Question,// ?
    Dot,     // .
    DotDot,  // ..
    Comma,   // ,
    Colon,   // :
    LParen,  // (
    RParen,  // )
    LBracket,// [
    RBracket,// ]
    LBrace,  // {
    RBrace,  // }

    Newline,
    Eof,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Token {
    pub kind: TokenKind,
    pub span: Span,
}
