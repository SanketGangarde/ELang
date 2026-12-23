use crate::token::{Span, Token, TokenKind};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LexError {
    pub message: String,
    pub span: Span,
}

impl std::fmt::Display for LexError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}:{}: {}", self.span.line, self.span.col, self.message)
    }
}

pub fn tokenize(src: &str) -> Result<Vec<Token>, LexError> {
    let chars: Vec<char> = src.chars().collect();
    let mut i = 0;
    let mut line = 1;
    let mut col = 1;
    let mut tokens = Vec::new();

    while i < chars.len() {
        let ch = chars[i];
        let start_span = Span::new(line, col);

        // Spaces & tabs & CR
        if ch == ' ' || ch == '\t' || ch == '\r' {
            i += 1;
            col += 1;
            continue;
        }

        // Newline
        if ch == '\n' {
            // Collapse consecutive newlines for cleaner parsing
            let push_nl = tokens
                .last()
                .map(|t: &Token| t.kind != TokenKind::Newline)
                .unwrap_or(false);
            if push_nl {
                tokens.push(Token {
                    kind: TokenKind::Newline,
                    span: start_span,
                });
            }
            i += 1;
            line += 1;
            col = 1;
            continue;
        }

        // Comments: // ...
        if ch == '/' && i + 1 < chars.len() && chars[i + 1] == '/' {
            i += 2;
            col += 2;
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
                col += 1;
            }
            continue;
        }

        // Strings
        if ch == '"' {
            i += 1;
            col += 1;
            let mut s = String::new();
            let mut closed = false;
            while i < chars.len() {
                let c = chars[i];
                if c == '"' {
                    i += 1;
                    col += 1;
                    closed = true;
                    break;
                }
                if c == '\n' {
                    return Err(LexError {
                        message: "unterminated string literal".into(),
                        span: start_span,
                    });
                }
                if c == '\\' {
                    i += 1;
                    col += 1;
                    if i >= chars.len() {
                        return Err(LexError {
                            message: "unterminated escape sequence".into(),
                            span: Span::new(line, col),
                        });
                    }
                    let esc = chars[i];
                    let mapped = match esc {
                        'n' => '\n',
                        't' => '\t',
                        'r' => '\r',
                        '\\' => '\\',
                        '"' => '"',
                        '0' => '\0',
                        other => {
                            return Err(LexError {
                                message: format!("unknown escape sequence '\\{}'", other),
                                span: Span::new(line, col),
                            });
                        }
                    };
                    s.push(mapped);
                    i += 1;
                    col += 1;
                } else {
                    s.push(c);
                    i += 1;
                    col += 1;
                }
            }
            if !closed {
                return Err(LexError {
                    message: "unterminated string literal".into(),
                    span: start_span,
                });
            }
            tokens.push(Token {
                kind: TokenKind::Str(s),
                span: start_span,
            });
            continue;
        }

        // Numbers (int or float)
        if ch.is_ascii_digit() {
            let start = i;
            while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '_') {
                i += 1;
                col += 1;
            }
            let mut is_float = false;
            // Only parse decimal if '.' is followed by digit (not '..' range!)
            if i + 1 < chars.len() && chars[i] == '.' && chars[i + 1].is_ascii_digit() {
                is_float = true;
                i += 1;
                col += 1;
                while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '_') {
                    i += 1;
                    col += 1;
                }
            }
            let raw: String = chars[start..i].iter().filter(|&&c| c != '_').collect();
            if is_float {
                let val: f64 = raw.parse().map_err(|_| LexError {
                    message: format!("invalid float literal '{}'", raw),
                    span: start_span,
                })?;
                tokens.push(Token {
                    kind: TokenKind::Float(val),
                    span: start_span,
                });
            } else {
                let val: i64 = raw.parse().map_err(|_| LexError {
                    message: format!("invalid integer literal '{}'", raw),
                    span: start_span,
                })?;
                tokens.push(Token {
                    kind: TokenKind::Int(val),
                    span: start_span,
                });
            }
            continue;
        }

        // Identifiers and keywords
        if ch.is_ascii_alphabetic() || ch == '_' {
            let start = i;
            while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') {
                i += 1;
                col += 1;
            }
            let ident: String = chars[start..i].iter().collect();
            let kind = match ident.as_str() {
                "let" => TokenKind::Let,
                "set" => TokenKind::Set,
                "write" => TokenKind::Write,
                "writeln" => TokenKind::Writeln,
                "if" => TokenKind::If,
                "else" => TokenKind::Else,
                "repeat" => TokenKind::Repeat,
                "in" => TokenKind::In,
                "break" => TokenKind::Break,
                "continue" => TokenKind::Continue,
                "fn" => TokenKind::Fn,
                "async" => TokenKind::Async,
                "await" => TokenKind::Await,
                "return" => TokenKind::Return,
                "struct" => TokenKind::Struct,
                "enum" => TokenKind::Enum,
                "trait" => TokenKind::Trait,
                "test" => TokenKind::Test,
                "assert" => TokenKind::Assert,
                "with" => TokenKind::With,
                "spawn" => TokenKind::Spawn,
                "match" => TokenKind::Match,
                "case" => TokenKind::Case,
                "arena" => TokenKind::Arena,
                "unsafe" => TokenKind::Unsafe,
                "extern" => TokenKind::Extern,
                "use" => TokenKind::Use,
                "end" => TokenKind::End,
                "true" => TokenKind::True,
                "false" => TokenKind::False,
                "mut" => TokenKind::Mut,
                "take" => TokenKind::Take,
                "read" => TokenKind::Read,
                "and" => TokenKind::And,
                "or" => TokenKind::Or,
                "not" => TokenKind::Not,
                "as" => TokenKind::As,
                "ok" => TokenKind::Ok,
                "err" => TokenKind::Err,
                _ => TokenKind::Ident(ident),
            };
            tokens.push(Token {
                kind,
                span: start_span,
            });
            continue;
        }

        // Two-char operators
        let next = chars.get(i + 1).copied();
        let two_char = match (ch, next) {
            ('=', Some('=')) => Some(TokenKind::EqEq),
            ('=', Some('>')) => Some(TokenKind::FatArrow),
            ('!', Some('=')) => Some(TokenKind::NotEq),
            ('<', Some('<')) => Some(TokenKind::Shl),
            ('>', Some('>')) => Some(TokenKind::Shr),
            ('<', Some('=')) => Some(TokenKind::LtEq),
            ('>', Some('=')) => Some(TokenKind::GtEq),
            ('-', Some('>')) => Some(TokenKind::Arrow),
            ('.', Some('.')) => Some(TokenKind::DotDot),
            _ => None,
        };
        if let Some(kind) = two_char {
            tokens.push(Token {
                kind,
                span: start_span,
            });
            i += 2;
            col += 2;
            continue;
        }

        // Single-char operators & punctuation
        let one_char = match ch {
            '+' => Some(TokenKind::Plus),
            '-' => Some(TokenKind::Minus),
            '*' => Some(TokenKind::Star),
            '/' => Some(TokenKind::Slash),
            '%' => Some(TokenKind::Percent),
            '&' => Some(TokenKind::Amp),
            '|' => Some(TokenKind::Pipe),
            '^' => Some(TokenKind::Caret),
            '~' => Some(TokenKind::Tilde),
            '=' => Some(TokenKind::Eq),
            '<' => Some(TokenKind::Lt),
            '>' => Some(TokenKind::Gt),
            '.' => Some(TokenKind::Dot),
            '?' => Some(TokenKind::Question),
            ',' => Some(TokenKind::Comma),
            ':' => Some(TokenKind::Colon),
            '(' => Some(TokenKind::LParen),
            ')' => Some(TokenKind::RParen),
            '[' => Some(TokenKind::LBracket),
            ']' => Some(TokenKind::RBracket),
            '{' => Some(TokenKind::LBrace),
            '}' => Some(TokenKind::RBrace),
            _ => None,
        };
        if let Some(kind) = one_char {
            tokens.push(Token {
                kind,
                span: start_span,
            });
            i += 1;
            col += 1;
            continue;
        }

        return Err(LexError {
            message: format!("unexpected character '{}'", ch),
            span: start_span,
        });
    }

    tokens.push(Token {
        kind: TokenKind::Eof,
        span: Span::new(line, col),
    });
    Ok(tokens)
}
