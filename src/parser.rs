use crate::ast::*;
use crate::token::{Span, Token, TokenKind};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError {
    pub message: String,
    pub span: Span,
}

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}:{}: {}", self.span.line, self.span.col, self.message)
    }
}

pub struct Parser {
    tokens: Vec<Token>,
    pos: usize,
}

impl Parser {
    pub fn new(tokens: Vec<Token>) -> Self {
        Self { tokens, pos: 0 }
    }

    fn peek(&self) -> &Token {
        self.tokens.get(self.pos).unwrap_or_else(|| self.tokens.last().unwrap())
    }

    fn peek_at(&self, offset: usize) -> &Token {
        self.tokens
            .get(self.pos + offset)
            .unwrap_or_else(|| self.tokens.last().unwrap())
    }

    fn advance(&mut self) -> Token {
        let tok = self.peek().clone();
        if self.pos + 1 < self.tokens.len() {
            self.pos += 1;
        }
        tok
    }

    fn skip_newlines(&mut self) {
        while self.peek().kind == TokenKind::Newline {
            self.advance();
        }
    }

    fn expect_stmt_end(&mut self) -> Result<(), ParseError> {
        match &self.peek().kind {
            TokenKind::Newline => {
                self.skip_newlines();
                Ok(())
            }
            TokenKind::Eof | TokenKind::End | TokenKind::Else | TokenKind::Case => Ok(()),
            _ => Err(ParseError {
                message: format!("expected end of line, found {:?}", self.peek().kind),
                span: self.peek().span,
            }),
        }
    }

    fn expect_ident(&mut self, what: &str) -> Result<(String, Span), ParseError> {
        let tok = self.peek().clone();
        match tok.kind {
            TokenKind::Ident(name) => {
                self.advance();
                Ok((name, tok.span))
            }
            _ => Err(ParseError {
                message: format!("expected {}, found {:?}", what, tok.kind),
                span: tok.span,
            }),
        }
    }

    fn expect_member_name(&mut self) -> Result<(String, Span), ParseError> {
        let tok = self.peek().clone();
        match tok.kind {
            TokenKind::Ident(name) => {
                self.advance();
                Ok((name, tok.span))
            }
            TokenKind::Read => {
                self.advance();
                Ok(("read".into(), tok.span))
            }
            TokenKind::Write => {
                self.advance();
                Ok(("write".into(), tok.span))
            }
            TokenKind::Set => {
                self.advance();
                Ok(("set".into(), tok.span))
            }
            _ => Err(ParseError {
                message: format!("expected field or method name, found {:?}", tok.kind),
                span: tok.span,
            }),
        }
    }

    fn expect(&mut self, expected: TokenKind, msg: &str) -> Result<Span, ParseError> {
        let tok = self.peek().clone();
        if tok.kind == expected {
            self.advance();
            Ok(tok.span)
        } else {
            Err(ParseError {
                message: format!("{}, found {:?}", msg, tok.kind),
                span: tok.span,
            })
        }
    }

    pub fn parse_program(&mut self) -> Result<Program, ParseError> {
        let mut items = Vec::new();
        self.skip_newlines();
        while self.peek().kind != TokenKind::Eof {
            let item = match &self.peek().kind {
                TokenKind::Use => TopItem::Use(self.parse_use()?),
                TokenKind::Fn => TopItem::Fn(self.parse_fn(false)?),
                TokenKind::Async => {
                    self.advance();
                    TopItem::Fn(self.parse_fn(true)?)
                }
                TokenKind::Extern => TopItem::ExternFn(self.parse_extern_fn()?),
                TokenKind::Struct => TopItem::Struct(self.parse_struct()?),
                TokenKind::Enum => TopItem::Enum(self.parse_enum()?),
                TokenKind::Trait => TopItem::Trait(self.parse_trait()?),
                TokenKind::Test => TopItem::Test(self.parse_test()?),
                _ => TopItem::Stmt(self.parse_stmt()?),
            };
            items.push(item);
            self.skip_newlines();
        }
        Ok(Program { items })
    }

    fn parse_use(&mut self) -> Result<UseDecl, ParseError> {
        let span = self.expect(TokenKind::Use, "expected 'use'")?;
        let tok = self.peek().clone();
        let path = match tok.kind {
            TokenKind::Str(s) => {
                self.advance();
                s
            }
            _ => {
                return Err(ParseError {
                    message: "expected quoted file path after 'use', e.g. use \"math.el\"".into(),
                    span: tok.span,
                });
            }
        };
        let stem = std::path::Path::new(&path)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_string();
        if stem.is_empty()
            || !stem
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_')
            || stem.chars().next().unwrap().is_ascii_digit()
        {
            return Err(ParseError {
                message: format!("invalid module name '{}' derived from '{}'", stem, path),
                span: tok.span,
            });
        }
        self.expect_stmt_end()?;
        Ok(UseDecl {
            path,
            alias: stem,
            span,
        })
    }

    fn parse_type(&mut self) -> Result<TypeExpr, ParseError> {
        if self.peek().kind == TokenKind::Fn
            || (matches!(&self.peek().kind, TokenKind::Ident(s) if s == "Fn")
                && self.peek_at(1).kind == TokenKind::LParen)
        {
            self.advance();
            self.expect(TokenKind::LParen, "expected '(' after 'fn'")?;
            let mut params = Vec::new();
            if self.peek().kind != TokenKind::RParen {
                loop {
                    params.push(self.parse_type()?);
                    if self.peek().kind == TokenKind::Comma {
                        self.advance();
                    } else {
                        break;
                    }
                }
            }
            self.expect(TokenKind::RParen, "expected ')' after function parameter types")?;
            let ret = if self.peek().kind == TokenKind::Arrow {
                self.advance();
                let rt = self.parse_type()?;
                match &rt {
                    TypeExpr::Named(n) if n == "void" => None,
                    _ => Some(Box::new(rt)),
                }
            } else {
                None
            };
            return Ok(TypeExpr::Fn { params, ret });
        }
        let (name, _) = self.expect_ident("type name")?;
        if name == "array" && self.peek().kind == TokenKind::LBracket {
            self.advance();
            let inner = self.parse_type()?;
            self.expect(TokenKind::Comma, "expected ',' before array size")?;
            let tok = self.peek().clone();
            let len = match tok.kind {
                TokenKind::Int(n) if n > 0 => {
                    self.advance();
                    n as usize
                }
                _ => {
                    return Err(ParseError {
                        message: "array size must be a positive integer literal".into(),
                        span: tok.span,
                    });
                }
            };
            self.expect(TokenKind::RBracket, "expected ']' after array size")?;
            Ok(TypeExpr::Array(Box::new(inner), len))
        } else if name == "map" && self.peek().kind == TokenKind::LBracket {
            self.advance();
            let key_ty = self.parse_type()?;
            self.expect(TokenKind::Comma, "expected ',' between map key and value types")?;
            let val_ty = self.parse_type()?;
            self.expect(TokenKind::RBracket, "expected ']' after map value type")?;
            Ok(TypeExpr::Map(Box::new(key_ty), Box::new(val_ty)))
        } else if (name == "list"
            || name == "Result"
            || name == "ptr"
            || name == "Thread"
            || name == "Future"
            || name == "Chan"
            || name == "Mutex"
            || name == "RwLock")
            && self.peek().kind == TokenKind::LBracket
        {
            self.advance();
            let inner = self.parse_type()?;
            self.expect(TokenKind::RBracket, "expected ']' after inner type")?;
            match name.as_str() {
                "list" => Ok(TypeExpr::List(Box::new(inner))),
                "ptr" => Ok(TypeExpr::Ptr(Box::new(inner))),
                "Thread" => Ok(TypeExpr::Thread(Box::new(inner))),
                "Future" => Ok(TypeExpr::Future(Box::new(inner))),
                "Chan" => Ok(TypeExpr::Chan(Box::new(inner))),
                "Mutex" => Ok(TypeExpr::Mutex(Box::new(inner))),
                "RwLock" => Ok(TypeExpr::RwLock(Box::new(inner))),
                _ => Ok(TypeExpr::Result(Box::new(inner))),
            }
        } else if self.peek().kind == TokenKind::Dot {
            self.advance();
            let (ty_name, _) = self.expect_ident("type name after '.'")?;
            if self.peek().kind == TokenKind::LBracket {
                let args = self.parse_type_args()?;
                Ok(TypeExpr::Generic {
                    module: Some(name),
                    name: ty_name,
                    args,
                })
            } else {
                Ok(TypeExpr::Qualified {
                    module: name,
                    name: ty_name,
                })
            }
        } else if self.peek().kind == TokenKind::LBracket {
            let args = self.parse_type_args()?;
            Ok(TypeExpr::Generic {
                module: None,
                name,
                args,
            })
        } else {
            Ok(TypeExpr::Named(name))
        }
    }

    fn parse_type_args(&mut self) -> Result<Vec<TypeExpr>, ParseError> {
        self.expect(TokenKind::LBracket, "expected '[' before type arguments")?;
        let mut args = Vec::new();
        if self.peek().kind != TokenKind::RBracket {
            loop {
                args.push(self.parse_type()?);
                if self.peek().kind == TokenKind::Comma {
                    self.advance();
                } else {
                    break;
                }
            }
        }
        if args.is_empty() {
            return Err(ParseError {
                message: "type argument list '[...]' cannot be empty".into(),
                span: self.peek().span,
            });
        }
        self.expect(TokenKind::RBracket, "expected ']' after type arguments")?;
        Ok(args)
    }

    fn parse_type_params(&mut self) -> Result<Vec<String>, ParseError> {
        if self.peek().kind != TokenKind::LBracket {
            return Ok(Vec::new());
        }
        self.advance();
        let mut tparams = Vec::new();
        if self.peek().kind != TokenKind::RBracket {
            loop {
                let (tp, _) = self.expect_ident("type parameter name")?;
                tparams.push(tp);
                if self.peek().kind == TokenKind::Comma {
                    self.advance();
                } else {
                    break;
                }
            }
        }
        if tparams.is_empty() {
            return Err(ParseError {
                message: "type parameter list '[...]' cannot be empty".into(),
                span: self.peek().span,
            });
        }
        self.expect(TokenKind::RBracket, "expected ']' after type parameters")?;
        Ok(tparams)
    }

    fn scan_matching_rbracket_at(&self, start_offset: usize) -> Option<usize> {
        if self.peek_at(start_offset).kind != TokenKind::LBracket {
            return None;
        }
        let mut depth = 0usize;
        let mut i = start_offset;
        loop {
            match self.peek_at(i).kind {
                TokenKind::LBracket => depth += 1,
                TokenKind::RBracket => {
                    depth -= 1;
                    if depth == 0 {
                        return Some(i);
                    }
                }
                TokenKind::Eof | TokenKind::Newline => return None,
                _ => {}
            }
            i += 1;
        }
    }

    fn looks_like_type_args(&self, obj_name: &str) -> bool {
        let Some(end_off) = self.scan_matching_rbracket_at(0) else {
            return false;
        };
        if end_off <= 1 {
            return false;
        }
        let mut has_comma = false;
        let mut has_nested_bracket = false;
        let mut has_fn = false;
        let mut has_dot = false;
        let mut first_ident: Option<&str> = None;
        let mut depth = 0usize;
        for i in 1..end_off {
            match &self.peek_at(i).kind {
                TokenKind::Ident(s) => {
                    if first_ident.is_none() {
                        first_ident = Some(s.as_str());
                    }
                    if s == "Fn" {
                        has_fn = true;
                    }
                }
                TokenKind::Fn => {
                    has_fn = true;
                }
                TokenKind::LParen | TokenKind::RParen | TokenKind::Arrow => {
                    if !has_fn {
                        return false;
                    }
                }
                TokenKind::Int(_) => {
                    if depth == 0 {
                        return false;
                    }
                }
                TokenKind::LBracket => {
                    depth += 1;
                    has_nested_bracket = true;
                }
                TokenKind::RBracket => {
                    if depth == 0 {
                        return false;
                    }
                    depth -= 1;
                }
                TokenKind::Comma => {
                    if depth == 0 {
                        has_comma = true;
                    }
                }
                TokenKind::Dot => {
                    has_dot = true;
                }
                _ => return false,
            }
        }
        let after = &self.peek_at(end_off + 1).kind;
        let is_builtin = first_ident.is_some_and(|s| {
            matches!(
                s,
                "int"
                    | "i8"
                    | "i16"
                    | "i32"
                    | "u8"
                    | "u16"
                    | "u32"
                    | "u64"
                    | "f32"
                    | "f64"
                    | "bool"
                    | "str"
                    | "bytes"
                    | "list"
                    | "array"
                    | "map"
                    | "ptr"
                    | "Thread"
                    | "Future"
                    | "Chan"
                    | "Mutex"
                    | "RwLock"
                    | "Result"
                    | "void"
            )
        });
        let first_upper = first_ident
            .and_then(|s| s.chars().next())
            .is_some_and(|c| c.is_ascii_uppercase());
        if *after == TokenKind::LParen {
            return has_fn
                || has_comma
                || has_nested_bracket
                || has_dot
                || is_builtin
                || first_upper;
        }
        if *after == TokenKind::Dot {
            let both_upper = obj_name.chars().next().is_some_and(|c| c.is_ascii_uppercase())
                && first_upper;
            return has_fn || has_comma || has_nested_bracket || is_builtin || both_upper;
        }
        false
    }

    fn scan_matching_rparen_at(&self, start_offset: usize) -> Option<usize> {
        if self.peek_at(start_offset).kind != TokenKind::LParen {
            return None;
        }
        let mut depth = 0usize;
        let mut i = start_offset;
        loop {
            match self.peek_at(i).kind {
                TokenKind::LParen | TokenKind::LBracket | TokenKind::LBrace => depth += 1,
                TokenKind::RParen | TokenKind::RBracket | TokenKind::RBrace => {
                    depth -= 1;
                    if depth == 0 {
                        return if self.peek_at(i).kind == TokenKind::RParen {
                            Some(i)
                        } else {
                            None
                        };
                    }
                }
                TokenKind::Eof | TokenKind::Newline => return None,
                _ => {}
            }
            i += 1;
        }
    }

    fn parse_lambda_params(&mut self) -> Result<Vec<LambdaParam>, ParseError> {
        self.expect(TokenKind::LParen, "expected '('")?;
        let mut params = Vec::new();
        if self.peek().kind != TokenKind::RParen {
            loop {
                let mode = self.parse_param_mode();
                let is_untyped = matches!(self.peek().kind, TokenKind::Ident(_))
                    && matches!(self.peek_at(1).kind, TokenKind::Comma | TokenKind::RParen);
                if is_untyped {
                    let (name, span) = self.expect_ident("parameter name")?;
                    params.push(LambdaParam {
                        name,
                        mode,
                        ty: None,
                        span,
                    });
                } else {
                    let (ty, name, span) = self.parse_typed_binding("parameter name")?;
                    params.push(LambdaParam {
                        name,
                        mode,
                        ty: Some(ty),
                        span,
                    });
                }
                if self.peek().kind == TokenKind::Comma {
                    self.advance();
                } else {
                    break;
                }
            }
        }
        self.expect(TokenKind::RParen, "expected ')' after lambda parameters")?;
        Ok(params)
    }

    fn parse_typed_binding(&mut self, name_label: &str) -> Result<(TypeExpr, String, Span), ParseError> {
        if matches!(self.peek().kind, TokenKind::Ident(_)) && self.peek_at(1).kind == TokenKind::Colon {
            let (name, span) = self.expect_ident(name_label)?;
            self.advance(); // ':'
            let ty = self.parse_type()?;
            Ok((ty, name, span))
        } else {
            let ty = self.parse_type()?;
            let (name, span) = self.expect_ident(name_label)?;
            Ok((ty, name, span))
        }
    }

    fn parse_param_mode(&mut self) -> ParamMode {
        match self.peek().kind {
            TokenKind::Mut => {
                self.advance();
                ParamMode::Mut
            }
            TokenKind::Take => {
                self.advance();
                ParamMode::Take
            }
            TokenKind::Read => {
                self.advance();
                ParamMode::Read
            }
            _ => ParamMode::Read,
        }
    }

    fn parse_params(&mut self) -> Result<Vec<Param>, ParseError> {
        self.expect(TokenKind::LParen, "expected '('")?;
        let mut params = Vec::new();
        if self.peek().kind != TokenKind::RParen {
            loop {
                let mode = self.parse_param_mode();
                let (ty, name, span) = self.parse_typed_binding("parameter name")?;
                params.push(Param {
                    name,
                    mode,
                    ty,
                    span,
                });
                if self.peek().kind == TokenKind::Comma {
                    self.advance();
                } else {
                    break;
                }
            }
        }
        self.expect(TokenKind::RParen, "expected ')' after parameters")?;
        Ok(params)
    }

    fn parse_method_params(&mut self) -> Result<(ParamMode, Span, Vec<Param>), ParseError> {
        self.expect(TokenKind::LParen, "expected '('")?;
        let self_mode = self.parse_param_mode();
        let (self_name, self_span) = self.expect_ident("'self'")?;
        if self_name != "self" {
            return Err(ParseError {
                message: format!(
                    "methods must take 'self', 'mut self', or 'take self' as their first parameter (found '{}')",
                    self_name
                ),
                span: self_span,
            });
        }
        let mut params = Vec::new();
        while self.peek().kind == TokenKind::Comma {
            self.advance();
            let mode = self.parse_param_mode();
            let (ty, name, span) = self.parse_typed_binding("parameter name")?;
            params.push(Param {
                name,
                mode,
                ty,
                span,
            });
        }
        self.expect(TokenKind::RParen, "expected ')' after method parameters")?;
        Ok((self_mode, self_span, params))
    }

    fn parse_ret_and_name(&mut self) -> Result<(Option<TypeExpr>, String), ParseError> {
        let has_no_return_type = if matches!(self.peek().kind, TokenKind::Ident(_)) {
            if self.peek_at(1).kind == TokenKind::LParen {
                true
            } else if let Some(end_off) = self.scan_matching_rbracket_at(1) {
                self.peek_at(end_off + 1).kind == TokenKind::LParen
            } else {
                false
            }
        } else {
            false
        };
        if has_no_return_type {
            let (name, _) = self.expect_ident("function name")?;
            Ok((None, name))
        } else {
            let ret = self.parse_type()?;
            let (name, _) = self.expect_ident("function name")?;
            Ok((Some(ret), name))
        }
    }

    fn parse_fn_header(
        &mut self,
    ) -> Result<(Option<TypeExpr>, String, Vec<String>, Vec<Param>), ParseError> {
        let (return_type, name) = self.parse_ret_and_name()?;
        let type_params = self.parse_type_params()?;
        let params = self.parse_params()?;
        Ok((return_type, name, type_params, params))
    }

    fn parse_method_sig(&mut self) -> Result<TraitMethodSig, ParseError> {
        let span = self.expect(TokenKind::Fn, "expected 'fn'")?;
        let (return_type, name) = self.parse_ret_and_name()?;
        let (self_mode, _, params) = self.parse_method_params()?;
        self.expect_stmt_end()?;
        Ok(TraitMethodSig {
            name,
            self_mode,
            params,
            return_type,
            span,
        })
    }

    fn parse_fn(&mut self, is_async: bool) -> Result<FnDecl, ParseError> {
        let span = self.expect(TokenKind::Fn, if is_async { "expected 'fn' after 'async'" } else { "expected 'fn'" })?;
        let (return_type, name, type_params, params) = self.parse_fn_header()?;
        self.expect_stmt_end()?;
        let body = self.parse_block(&[TokenKind::End])?;
        self.expect(TokenKind::End, "expected 'end' to close function")?;
        self.expect_stmt_end()?;
        Ok(FnDecl {
            name,
            type_params,
            params,
            return_type,
            body,
            is_async,
            span,
        })
    }

    fn parse_extern_fn(&mut self) -> Result<ExternFnDecl, ParseError> {
        let span = self.expect(TokenKind::Extern, "expected 'extern'")?;
        self.expect(TokenKind::Fn, "expected 'fn' after 'extern'")?;
        let (return_type, name, type_params, params) = self.parse_fn_header()?;
        if !type_params.is_empty() {
            return Err(ParseError {
                message: "extern functions cannot have generic type parameters".into(),
                span,
            });
        }
        self.expect_stmt_end()?;
        Ok(ExternFnDecl {
            name,
            params,
            return_type,
            span,
        })
    }

    fn parse_trait(&mut self) -> Result<TraitDecl, ParseError> {
        let span = self.expect(TokenKind::Trait, "expected 'trait'")?;
        let (name, _) = self.expect_ident("trait name")?;
        self.expect_stmt_end()?;
        let mut methods = Vec::new();
        while self.peek().kind != TokenKind::End && self.peek().kind != TokenKind::Eof {
            methods.push(self.parse_method_sig()?);
        }
        self.expect(TokenKind::End, "expected 'end' to close trait")?;
        self.expect_stmt_end()?;
        Ok(TraitDecl {
            name,
            methods,
            span,
        })
    }

    fn parse_struct(&mut self) -> Result<StructDecl, ParseError> {
        let span = self.expect(TokenKind::Struct, "expected 'struct'")?;
        let (name, _) = self.expect_ident("struct name")?;
        let type_params = self.parse_type_params()?;
        let mut traits = Vec::new();
        if self.peek().kind == TokenKind::With {
            self.advance();
            loop {
                let tspan = self.peek().span;
                let tty = self.parse_type()?;
                if !matches!(tty, TypeExpr::Named(_) | TypeExpr::Qualified { .. }) {
                    return Err(ParseError {
                        message: "expected trait name after 'with'".into(),
                        span: tspan,
                    });
                }
                traits.push((tty, tspan));
                if self.peek().kind == TokenKind::Comma {
                    self.advance();
                } else {
                    break;
                }
            }
        }
        self.expect_stmt_end()?;
        let mut fields = Vec::new();
        let mut methods = Vec::new();
        while self.peek().kind != TokenKind::End && self.peek().kind != TokenKind::Eof {
            if self.peek().kind == TokenKind::Fn && self.peek_at(1).kind != TokenKind::LParen {
                let mspan = self.advance().span;
                let (return_type, mname) = self.parse_ret_and_name()?;
                let (self_mode, self_span, params) = self.parse_method_params()?;
                self.expect_stmt_end()?;
                let body = self.parse_block(&[TokenKind::End])?;
                self.expect(TokenKind::End, "expected 'end' to close method")?;
                self.expect_stmt_end()?;
                methods.push(MethodDecl {
                    name: mname,
                    self_mode,
                    self_span,
                    params,
                    return_type,
                    body,
                    span: mspan,
                });
            } else {
                let ty = self.parse_type()?;
                let (fname, fspan) = self.expect_ident("field name")?;
                fields.push(FieldDecl {
                    name: fname,
                    ty,
                    span: fspan,
                });
                self.expect_stmt_end()?;
            }
        }
        self.expect(TokenKind::End, "expected 'end' to close struct")?;
        self.expect_stmt_end()?;
        Ok(StructDecl {
            name,
            type_params,
            traits,
            fields,
            methods,
            span,
        })
    }

    fn parse_test(&mut self) -> Result<TestDecl, ParseError> {
        let span = self.expect(TokenKind::Test, "expected 'test'")?;
        let tok = self.peek().clone();
        let name = match tok.kind {
            TokenKind::Str(s) => {
                self.advance();
                s
            }
            _ => {
                return Err(ParseError {
                    message: "expected quoted test name after 'test', e.g. test \"my test\"".into(),
                    span: tok.span,
                });
            }
        };
        self.expect_stmt_end()?;
        let body = self.parse_block(&[TokenKind::End])?;
        self.expect(TokenKind::End, "expected 'end' to close test")?;
        self.expect_stmt_end()?;
        Ok(TestDecl { name, body, span })
    }

    fn parse_enum(&mut self) -> Result<EnumDecl, ParseError> {
        let span = self.expect(TokenKind::Enum, "expected 'enum'")?;
        let (name, _) = self.expect_ident("enum name")?;
        let type_params = self.parse_type_params()?;
        self.expect_stmt_end()?;
        let mut variants = Vec::new();
        while self.peek().kind != TokenKind::End && self.peek().kind != TokenKind::Eof {
            let (vname, vspan) = self.expect_ident("enum variant name")?;
            let mut fields = Vec::new();
            if self.peek().kind == TokenKind::LParen {
                self.advance();
                if self.peek().kind != TokenKind::RParen {
                    loop {
                        let (ty, fname, fspan) = self.parse_typed_binding("variant field name")?;
                        fields.push(FieldDecl {
                            name: fname,
                            ty,
                            span: fspan,
                        });
                        if self.peek().kind == TokenKind::Comma {
                            self.advance();
                        } else {
                            break;
                        }
                    }
                }
                self.expect(TokenKind::RParen, "expected ')' after variant fields")?;
            }
            self.expect_stmt_end()?;
            variants.push(EnumVariantDecl {
                name: vname,
                fields,
                span: vspan,
            });
        }
        self.expect(TokenKind::End, "expected 'end' to close enum")?;
        self.expect_stmt_end()?;
        Ok(EnumDecl {
            name,
            type_params,
            variants,
            span,
        })
    }

    fn parse_block(&mut self, terminators: &[TokenKind]) -> Result<Vec<Stmt>, ParseError> {
        let mut stmts = Vec::new();
        self.skip_newlines();
        while self.peek().kind != TokenKind::Eof && !terminators.contains(&self.peek().kind) {
            stmts.push(self.parse_stmt()?);
            self.skip_newlines();
        }
        Ok(stmts)
    }

    fn parse_stmt(&mut self) -> Result<Stmt, ParseError> {
        let tok = self.peek().clone();
        match tok.kind {
            TokenKind::Let => {
                self.advance();
                let is_inferred =
                    matches!(self.peek().kind, TokenKind::Ident(_)) && self.peek_at(1).kind == TokenKind::Eq;
                let (ty, name) = if is_inferred {
                    let (name, _) = self.expect_ident("variable name")?;
                    (None, name)
                } else {
                    let ty = self.parse_type()?;
                    let (name, _) = self.expect_ident("variable name")?;
                    (Some(ty), name)
                };
                self.expect(TokenKind::Eq, "expected '=' in let statement")?;
                let value = self.parse_expr()?;
                self.expect_stmt_end()?;
                Ok(Stmt::Let {
                    name,
                    ty,
                    value,
                    span: tok.span,
                })
            }
            TokenKind::Set => {
                self.advance();
                let lhs = self.parse_postfix()?;
                let target = match lhs.kind {
                    ExprKind::Ident(name) => AssignTarget::Var(name),
                    ExprKind::FieldAccess { object, field, .. } => AssignTarget::Field {
                        object: *object,
                        field,
                    },
                    ExprKind::Index { object, index } => AssignTarget::Index {
                        object: *object,
                        index: *index,
                    },
                    _ => {
                        return Err(ParseError {
                            message: "invalid assignment target in 'set'".into(),
                            span: lhs.span,
                        });
                    }
                };
                self.expect(TokenKind::Eq, "expected '=' in set statement")?;
                let value = self.parse_expr()?;
                self.expect_stmt_end()?;
                Ok(Stmt::Set {
                    target,
                    value,
                    span: tok.span,
                })
            }
            TokenKind::Write | TokenKind::Writeln => {
                let newline = tok.kind == TokenKind::Writeln;
                self.advance();
                let mut values = Vec::new();
                if !matches!(
                    self.peek().kind,
                    TokenKind::Newline
                        | TokenKind::End
                        | TokenKind::Else
                        | TokenKind::Case
                        | TokenKind::Eof
                ) {
                    loop {
                        values.push(self.parse_expr()?);
                        if self.peek().kind == TokenKind::Comma {
                            self.advance();
                        } else {
                            break;
                        }
                    }
                }
                self.expect_stmt_end()?;
                Ok(Stmt::Write {
                    values,
                    newline,
                    span: tok.span,
                })
            }
            TokenKind::If => {
                self.advance();
                let cond = self.parse_expr()?;
                self.expect_stmt_end()?;
                let then_body = self.parse_block(&[TokenKind::Else, TokenKind::End])?;
                let else_body = if self.peek().kind == TokenKind::Else {
                    self.advance();
                    self.expect_stmt_end()?;
                    self.parse_block(&[TokenKind::End])?
                } else {
                    Vec::new()
                };
                self.expect(TokenKind::End, "expected 'end' to close if block")?;
                self.expect_stmt_end()?;
                Ok(Stmt::If {
                    cond,
                    then_body,
                    else_body,
                    span: tok.span,
                })
            }
            TokenKind::Match => {
                self.advance();
                let expr = self.parse_expr()?;
                self.expect_stmt_end()?;
                let mut cases = Vec::new();
                while self.peek().kind == TokenKind::Case {
                    let cspan = self.advance().span;
                    let (first, _) = self.expect_ident("enum name in case")?;
                    let first_targs = if self.peek().kind == TokenKind::LBracket {
                        self.parse_type_args()?
                    } else {
                        Vec::new()
                    };
                    self.expect(TokenKind::Dot, "expected '.' in case pattern")?;
                    let (second, _) = self.expect_ident("variant or enum name in case")?;
                    let (module, enum_name, type_args, variant) =
                        if self.peek().kind == TokenKind::LBracket || self.peek().kind == TokenKind::Dot {
                            let second_targs = if self.peek().kind == TokenKind::LBracket {
                                self.parse_type_args()?
                            } else {
                                Vec::new()
                            };
                            self.expect(TokenKind::Dot, "expected '.' before variant name in case")?;
                            let (third, _) = self.expect_ident("variant name in case")?;
                            (Some(first), second, second_targs, third)
                        } else {
                            (None, first, first_targs, second)
                        };
                    let mut bindings = Vec::new();
                    if self.peek().kind == TokenKind::LParen {
                        self.advance();
                        if self.peek().kind != TokenKind::RParen {
                            loop {
                                let (bname, bspan) = self.expect_ident("binding variable name")?;
                                bindings.push((bname, bspan));
                                if self.peek().kind == TokenKind::Comma {
                                    self.advance();
                                } else {
                                    break;
                                }
                            }
                        }
                        self.expect(TokenKind::RParen, "expected ')' after case bindings")?;
                    }
                    self.expect_stmt_end()?;
                    let body =
                        self.parse_block(&[TokenKind::Case, TokenKind::Else, TokenKind::End])?;
                    cases.push(MatchCase {
                        module,
                        enum_name,
                        type_args,
                        variant,
                        bindings,
                        body,
                        span: cspan,
                    });
                }
                let else_body = if self.peek().kind == TokenKind::Else {
                    self.advance();
                    self.expect_stmt_end()?;
                    self.parse_block(&[TokenKind::End])?
                } else {
                    Vec::new()
                };
                self.expect(TokenKind::End, "expected 'end' to close match block")?;
                self.expect_stmt_end()?;
                Ok(Stmt::Match {
                    expr,
                    cases,
                    else_body,
                    span: tok.span,
                })
            }
            TokenKind::Repeat => {
                self.advance();
                let is_repeat_in_single = matches!(self.peek().kind, TokenKind::Ident(_))
                    && self.peek_at(1).kind == TokenKind::In;
                let is_repeat_in_kv = matches!(self.peek().kind, TokenKind::Ident(_))
                    && self.peek_at(1).kind == TokenKind::Comma
                    && matches!(self.peek_at(2).kind, TokenKind::Ident(_))
                    && self.peek_at(3).kind == TokenKind::In;
                if is_repeat_in_single || is_repeat_in_kv {
                    let (var, _) = self.expect_ident("loop variable")?;
                    let val_var = if is_repeat_in_kv {
                        self.advance(); // comma
                        let (vv, _) = self.expect_ident("value loop variable")?;
                        Some(vv)
                    } else {
                        None
                    };
                    self.expect(TokenKind::In, "expected 'in'")?;
                    let iter = self.parse_expr()?;
                    self.expect_stmt_end()?;
                    let body = self.parse_block(&[TokenKind::End])?;
                    self.expect(TokenKind::End, "expected 'end' to close repeat block")?;
                    self.expect_stmt_end()?;
                    Ok(Stmt::RepeatIn {
                        var,
                        val_var,
                        iter,
                        body,
                        span: tok.span,
                    })
                } else {
                    let cond = self.parse_expr()?;
                    self.expect_stmt_end()?;
                    let body = self.parse_block(&[TokenKind::End])?;
                    self.expect(TokenKind::End, "expected 'end' to close repeat block")?;
                    self.expect_stmt_end()?;
                    Ok(Stmt::RepeatWhile {
                        cond,
                        body,
                        span: tok.span,
                    })
                }
            }
            TokenKind::Break => {
                self.advance();
                self.expect_stmt_end()?;
                Ok(Stmt::Break { span: tok.span })
            }
            TokenKind::Continue => {
                self.advance();
                self.expect_stmt_end()?;
                Ok(Stmt::Continue { span: tok.span })
            }
            TokenKind::Return => {
                self.advance();
                let value = if matches!(
                    self.peek().kind,
                    TokenKind::Newline
                        | TokenKind::End
                        | TokenKind::Else
                        | TokenKind::Case
                        | TokenKind::Eof
                ) {
                    None
                } else {
                    Some(self.parse_expr()?)
                };
                self.expect_stmt_end()?;
                Ok(Stmt::Return {
                    value,
                    span: tok.span,
                })
            }
            TokenKind::Arena => {
                self.advance();
                let (name, _) = self.expect_ident("arena name")?;
                let size = if self.peek().kind == TokenKind::LParen {
                    self.advance();
                    let sz = self.parse_expr()?;
                    self.expect(TokenKind::RParen, "expected ')' after arena size")?;
                    Some(sz)
                } else {
                    None
                };
                self.expect_stmt_end()?;
                let body = self.parse_block(&[TokenKind::End])?;
                self.expect(TokenKind::End, "expected 'end' to close arena block")?;
                self.expect_stmt_end()?;
                Ok(Stmt::Arena {
                    name,
                    size,
                    body,
                    span: tok.span,
                })
            }
            TokenKind::Assert => {
                self.advance();
                let cond = self.parse_expr()?;
                let msg = if self.peek().kind == TokenKind::Comma {
                    self.advance();
                    Some(self.parse_expr()?)
                } else {
                    None
                };
                self.expect_stmt_end()?;
                Ok(Stmt::Assert {
                    cond,
                    msg,
                    span: tok.span,
                })
            }
            TokenKind::Unsafe => {
                self.advance();
                self.expect_stmt_end()?;
                let body = self.parse_block(&[TokenKind::End])?;
                self.expect(TokenKind::End, "expected 'end' to close unsafe block")?;
                self.expect_stmt_end()?;
                Ok(Stmt::Unsafe {
                    body,
                    span: tok.span,
                })
            }
            _ => {
                let expr = self.parse_expr()?;
                self.expect_stmt_end()?;
                Ok(Stmt::Expr {
                    span: expr.span,
                    expr,
                })
            }
        }
    }

    fn parse_expr(&mut self) -> Result<Expr, ParseError> {
        self.parse_or()
    }

    fn parse_or(&mut self) -> Result<Expr, ParseError> {
        let mut left = self.parse_and()?;
        while self.peek().kind == TokenKind::Or {
            let span = self.advance().span;
            let right = self.parse_and()?;
            left = Expr {
                kind: ExprKind::Binary {
                    op: BinOp::Or,
                    left: Box::new(left),
                    right: Box::new(right),
                },
                span,
            };
        }
        Ok(left)
    }

    fn parse_and(&mut self) -> Result<Expr, ParseError> {
        let mut left = self.parse_equality()?;
        while self.peek().kind == TokenKind::And {
            let span = self.advance().span;
            let right = self.parse_equality()?;
            left = Expr {
                kind: ExprKind::Binary {
                    op: BinOp::And,
                    left: Box::new(left),
                    right: Box::new(right),
                },
                span,
            };
        }
        Ok(left)
    }

    fn parse_equality(&mut self) -> Result<Expr, ParseError> {
        let mut left = self.parse_comparison()?;
        loop {
            let op = match self.peek().kind {
                TokenKind::EqEq => BinOp::Eq,
                TokenKind::NotEq => BinOp::NotEq,
                _ => break,
            };
            let span = self.advance().span;
            let right = self.parse_comparison()?;
            left = Expr {
                kind: ExprKind::Binary {
                    op,
                    left: Box::new(left),
                    right: Box::new(right),
                },
                span,
            };
        }
        Ok(left)
    }

    fn parse_comparison(&mut self) -> Result<Expr, ParseError> {
        let mut left = self.parse_range()?;
        loop {
            let op = match self.peek().kind {
                TokenKind::Lt => BinOp::Lt,
                TokenKind::LtEq => BinOp::LtEq,
                TokenKind::Gt => BinOp::Gt,
                TokenKind::GtEq => BinOp::GtEq,
                _ => break,
            };
            let span = self.advance().span;
            let right = self.parse_range()?;
            left = Expr {
                kind: ExprKind::Binary {
                    op,
                    left: Box::new(left),
                    right: Box::new(right),
                },
                span,
            };
        }
        Ok(left)
    }

    fn parse_range(&mut self) -> Result<Expr, ParseError> {
        let left = self.parse_bit_or()?;
        if self.peek().kind == TokenKind::DotDot {
            let span = self.advance().span;
            let right = self.parse_bit_or()?;
            return Ok(Expr {
                kind: ExprKind::Range {
                    start: Box::new(left),
                    end: Box::new(right),
                },
                span,
            });
        }
        Ok(left)
    }

    fn parse_bit_or(&mut self) -> Result<Expr, ParseError> {
        let mut left = self.parse_bit_xor()?;
        while self.peek().kind == TokenKind::Pipe {
            let span = self.advance().span;
            let right = self.parse_bit_xor()?;
            left = Expr {
                kind: ExprKind::Binary {
                    op: BinOp::BitOr,
                    left: Box::new(left),
                    right: Box::new(right),
                },
                span,
            };
        }
        Ok(left)
    }

    fn parse_bit_xor(&mut self) -> Result<Expr, ParseError> {
        let mut left = self.parse_bit_and()?;
        while self.peek().kind == TokenKind::Caret {
            let span = self.advance().span;
            let right = self.parse_bit_and()?;
            left = Expr {
                kind: ExprKind::Binary {
                    op: BinOp::BitXor,
                    left: Box::new(left),
                    right: Box::new(right),
                },
                span,
            };
        }
        Ok(left)
    }

    fn parse_bit_and(&mut self) -> Result<Expr, ParseError> {
        let mut left = self.parse_shift()?;
        while self.peek().kind == TokenKind::Amp {
            let span = self.advance().span;
            let right = self.parse_shift()?;
            left = Expr {
                kind: ExprKind::Binary {
                    op: BinOp::BitAnd,
                    left: Box::new(left),
                    right: Box::new(right),
                },
                span,
            };
        }
        Ok(left)
    }

    fn parse_shift(&mut self) -> Result<Expr, ParseError> {
        let mut left = self.parse_term()?;
        loop {
            let op = match self.peek().kind {
                TokenKind::Shl => BinOp::Shl,
                TokenKind::Shr => BinOp::Shr,
                _ => break,
            };
            let span = self.advance().span;
            let right = self.parse_term()?;
            left = Expr {
                kind: ExprKind::Binary {
                    op,
                    left: Box::new(left),
                    right: Box::new(right),
                },
                span,
            };
        }
        Ok(left)
    }

    fn parse_term(&mut self) -> Result<Expr, ParseError> {
        let mut left = self.parse_factor()?;
        loop {
            let op = match self.peek().kind {
                TokenKind::Plus => BinOp::Add,
                TokenKind::Minus => BinOp::Sub,
                _ => break,
            };
            let span = self.advance().span;
            let right = self.parse_factor()?;
            left = Expr {
                kind: ExprKind::Binary {
                    op,
                    left: Box::new(left),
                    right: Box::new(right),
                },
                span,
            };
        }
        Ok(left)
    }

    fn parse_factor(&mut self) -> Result<Expr, ParseError> {
        let mut left = self.parse_cast()?;
        loop {
            let op = match self.peek().kind {
                TokenKind::Star => BinOp::Mul,
                TokenKind::Slash => BinOp::Div,
                TokenKind::Percent => BinOp::Mod,
                _ => break,
            };
            let span = self.advance().span;
            let right = self.parse_cast()?;
            left = Expr {
                kind: ExprKind::Binary {
                    op,
                    left: Box::new(left),
                    right: Box::new(right),
                },
                span,
            };
        }
        Ok(left)
    }

    fn parse_cast(&mut self) -> Result<Expr, ParseError> {
        let mut expr = self.parse_unary()?;
        while self.peek().kind == TokenKind::As {
            let span = self.advance().span;
            let ty = self.parse_type()?;
            expr = Expr {
                kind: ExprKind::Cast {
                    expr: Box::new(expr),
                    ty,
                },
                span,
            };
        }
        Ok(expr)
    }

    fn parse_unary(&mut self) -> Result<Expr, ParseError> {
        match self.peek().kind {
            TokenKind::Minus => {
                let span = self.advance().span;
                let expr = self.parse_unary()?;
                Ok(Expr {
                    kind: ExprKind::Unary {
                        op: UnOp::Neg,
                        expr: Box::new(expr),
                    },
                    span,
                })
            }
            TokenKind::Tilde => {
                let span = self.advance().span;
                let expr = self.parse_unary()?;
                Ok(Expr {
                    kind: ExprKind::Unary {
                        op: UnOp::BitNot,
                        expr: Box::new(expr),
                    },
                    span,
                })
            }
            TokenKind::Not => {
                let span = self.advance().span;
                let expr = self.parse_unary()?;
                Ok(Expr {
                    kind: ExprKind::Unary {
                        op: UnOp::Not,
                        expr: Box::new(expr),
                    },
                    span,
                })
            }
            TokenKind::Await => {
                let span = self.advance().span;
                let expr = self.parse_unary()?;
                Ok(Expr {
                    kind: ExprKind::Await(Box::new(expr)),
                    span,
                })
            }
            _ => self.parse_postfix(),
        }
    }

    fn parse_postfix(&mut self) -> Result<Expr, ParseError> {
        let mut expr = self.parse_primary()?;
        loop {
            match self.peek().kind {
                TokenKind::Dot => {
                    let span = self.advance().span;
                    let (member, _) = self.expect_member_name()?;
                    let type_args = if self.peek().kind == TokenKind::LBracket
                        && self.looks_like_type_args(&member)
                    {
                        self.parse_type_args()?
                    } else {
                        Vec::new()
                    };
                    if self.peek().kind == TokenKind::LParen {
                        let is_struct_lit = matches!(self.peek_at(1).kind, TokenKind::Ident(_))
                            && self.peek_at(2).kind == TokenKind::Colon;
                        if is_struct_lit {
                            if let ExprKind::Ident(module_name) = expr.kind {
                                let fields = self.parse_struct_fields()?;
                                expr = Expr {
                                    kind: ExprKind::ModuleStructLit {
                                        module: module_name,
                                        name: member,
                                        type_args,
                                        fields,
                                    },
                                    span,
                                };
                                continue;
                            }
                        }
                        let args = self.parse_arg_list()?;
                        expr = Expr {
                            kind: ExprKind::MethodCall {
                                object: Box::new(expr),
                                method: member,
                                type_args,
                                args,
                            },
                            span,
                        };
                    } else {
                        expr = Expr {
                            kind: ExprKind::FieldAccess {
                                object: Box::new(expr),
                                field: member,
                                type_args,
                            },
                            span,
                        };
                    }
                }
                TokenKind::LBracket => {
                    let span = self.advance().span;
                    let index = self.parse_expr()?;
                    self.expect(TokenKind::RBracket, "expected ']' after index")?;
                    expr = Expr {
                        kind: ExprKind::Index {
                            object: Box::new(expr),
                            index: Box::new(index),
                        },
                        span,
                    };
                }
                TokenKind::LParen => {
                    let span = self.peek().span;
                    let args = self.parse_arg_list()?;
                    expr = Expr {
                        kind: ExprKind::CallExpr {
                            callee: Box::new(expr),
                            args,
                        },
                        span,
                    };
                }
                TokenKind::Question => {
                    let span = self.advance().span;
                    expr = Expr {
                        kind: ExprKind::Try(Box::new(expr)),
                        span,
                    };
                }
                _ => break,
            }
        }
        Ok(expr)
    }

    fn parse_struct_fields(&mut self) -> Result<Vec<(String, Expr)>, ParseError> {
        self.expect(TokenKind::LParen, "expected '('")?;
        let mut fields = Vec::new();
        while self.peek().kind != TokenKind::RParen {
            let (fname, _) = self.expect_ident("field name")?;
            self.expect(TokenKind::Colon, "expected ':' after field name")?;
            let val = self.parse_expr()?;
            fields.push((fname, val));
            if self.peek().kind == TokenKind::Comma {
                self.advance();
            } else {
                break;
            }
        }
        self.expect(TokenKind::RParen, "expected ')' after struct literal")?;
        Ok(fields)
    }

    fn parse_arg_list(&mut self) -> Result<Vec<Expr>, ParseError> {
        self.expect(TokenKind::LParen, "expected '('")?;
        let mut args = Vec::new();
        if self.peek().kind != TokenKind::RParen {
            loop {
                args.push(self.parse_expr()?);
                if self.peek().kind == TokenKind::Comma {
                    self.advance();
                } else {
                    break;
                }
            }
        }
        self.expect(TokenKind::RParen, "expected ')'")?;
        Ok(args)
    }

    fn parse_primary(&mut self) -> Result<Expr, ParseError> {
        let tok = self.peek().clone();
        match tok.kind {
            TokenKind::Int(v) => {
                self.advance();
                Ok(Expr {
                    kind: ExprKind::Int(v),
                    span: tok.span,
                })
            }
            TokenKind::Float(v) => {
                self.advance();
                Ok(Expr {
                    kind: ExprKind::Float(v),
                    span: tok.span,
                })
            }
            TokenKind::Str(s) => {
                self.advance();
                Ok(Expr {
                    kind: ExprKind::Str(s),
                    span: tok.span,
                })
            }
            TokenKind::True => {
                self.advance();
                Ok(Expr {
                    kind: ExprKind::Bool(true),
                    span: tok.span,
                })
            }
            TokenKind::False => {
                self.advance();
                Ok(Expr {
                    kind: ExprKind::Bool(false),
                    span: tok.span,
                })
            }
            TokenKind::Ok => {
                self.advance();
                self.expect(TokenKind::LParen, "expected '(' after 'ok'")?;
                let inner = self.parse_expr()?;
                self.expect(TokenKind::RParen, "expected ')' after ok value")?;
                Ok(Expr {
                    kind: ExprKind::Ok(Box::new(inner)),
                    span: tok.span,
                })
            }
            TokenKind::Err => {
                self.advance();
                self.expect(TokenKind::LParen, "expected '(' after 'err'")?;
                let inner = self.parse_expr()?;
                self.expect(TokenKind::RParen, "expected ')' after err message")?;
                Ok(Expr {
                    kind: ExprKind::Err(Box::new(inner)),
                    span: tok.span,
                })
            }
            TokenKind::Spawn => {
                self.advance();
                let (first, _) = self.expect_ident("function name after 'spawn'")?;
                let (module, callee) = if self.peek().kind == TokenKind::Dot {
                    self.advance();
                    let (fn_name, _) = self.expect_ident("function name after '.'")?;
                    (Some(first), fn_name)
                } else {
                    (None, first)
                };
                let type_args = if self.peek().kind == TokenKind::LBracket
                    && self.looks_like_type_args(&callee)
                {
                    self.parse_type_args()?
                } else {
                    Vec::new()
                };
                let args = self.parse_arg_list()?;
                Ok(Expr {
                    kind: ExprKind::Spawn {
                        module,
                        callee,
                        type_args,
                        args,
                    },
                    span: tok.span,
                })
            }
            TokenKind::Ident(name) => {
                self.advance();
                let type_args = if self.peek().kind == TokenKind::LBracket
                    && self.looks_like_type_args(&name)
                {
                    self.parse_type_args()?
                } else {
                    Vec::new()
                };
                if self.peek().kind == TokenKind::LParen {
                    let is_struct_lit = matches!(self.peek_at(1).kind, TokenKind::Ident(_))
                        && self.peek_at(2).kind == TokenKind::Colon;
                    if is_struct_lit {
                        let fields = self.parse_struct_fields()?;
                        Ok(Expr {
                            kind: ExprKind::StructLit {
                                name,
                                type_args,
                                fields,
                            },
                            span: tok.span,
                        })
                    } else {
                        let args = self.parse_arg_list()?;
                        Ok(Expr {
                            kind: ExprKind::Call {
                                callee: name,
                                type_args,
                                args,
                            },
                            span: tok.span,
                        })
                    }
                } else if !type_args.is_empty() {
                    Ok(Expr {
                        kind: ExprKind::GenericRef { name, type_args },
                        span: tok.span,
                    })
                } else {
                    Ok(Expr {
                        kind: ExprKind::Ident(name),
                        span: tok.span,
                    })
                }
            }
            TokenKind::LBracket => {
                self.advance();
                let mut items = Vec::new();
                if self.peek().kind != TokenKind::RBracket {
                    loop {
                        items.push(self.parse_expr()?);
                        if self.peek().kind == TokenKind::Comma {
                            self.advance();
                        } else {
                            break;
                        }
                    }
                }
                self.expect(TokenKind::RBracket, "expected ']' after list literal")?;
                Ok(Expr {
                    kind: ExprKind::List(items),
                    span: tok.span,
                })
            }
            TokenKind::LBrace => {
                self.advance();
                self.skip_newlines();
                let mut entries = Vec::new();
                while self.peek().kind != TokenKind::RBrace && self.peek().kind != TokenKind::Eof {
                    let bare_key = if self.peek_at(1).kind == TokenKind::Colon {
                        match &self.peek().kind {
                            TokenKind::Ident(k) => Some(k.clone()),
                            TokenKind::Ok => Some("ok".into()),
                            TokenKind::Err => Some("err".into()),
                            TokenKind::Set => Some("set".into()),
                            TokenKind::Read => Some("read".into()),
                            TokenKind::Write => Some("write".into()),
                            TokenKind::Match => Some("match".into()),
                            _ => None,
                        }
                    } else {
                        None
                    };
                    let key_expr = if let Some(kname) = bare_key {
                        let kspan = self.advance().span;
                        Expr {
                            kind: ExprKind::Str(kname),
                            span: kspan,
                        }
                    } else {
                        self.parse_expr()?
                    };
                    self.expect(TokenKind::Colon, "expected ':' after map key")?;
                    self.skip_newlines();
                    let val_expr = self.parse_expr()?;
                    entries.push((key_expr, val_expr));
                    self.skip_newlines();
                    if self.peek().kind == TokenKind::Comma {
                        self.advance();
                        self.skip_newlines();
                    } else {
                        break;
                    }
                }
                self.expect(TokenKind::RBrace, "expected '}' after map literal")?;
                Ok(Expr {
                    kind: ExprKind::Map(entries),
                    span: tok.span,
                })
            }
            TokenKind::LParen => {
                let is_lambda = self
                    .scan_matching_rparen_at(0)
                    .is_some_and(|end_off| self.peek_at(end_off + 1).kind == TokenKind::FatArrow);
                if is_lambda {
                    let params = self.parse_lambda_params()?;
                    self.expect(TokenKind::FatArrow, "expected '=>'")?;
                    if self.peek().kind == TokenKind::Newline {
                        self.expect_stmt_end()?;
                        let body = self.parse_block(&[TokenKind::End])?;
                        self.expect(TokenKind::End, "expected 'end' to close lambda block")?;
                        Ok(Expr {
                            kind: ExprKind::Lambda {
                                params,
                                body,
                                is_expr_body: false,
                                span: tok.span,
                            },
                            span: tok.span,
                        })
                    } else {
                        let body_span = self.peek().span;
                        let body_expr = self.parse_expr()?;
                        Ok(Expr {
                            kind: ExprKind::Lambda {
                                params,
                                body: vec![Stmt::Expr {
                                    expr: body_expr,
                                    span: body_span,
                                }],
                                is_expr_body: true,
                                span: tok.span,
                            },
                            span: tok.span,
                        })
                    }
                } else {
                    self.advance();
                    let expr = self.parse_expr()?;
                    self.expect(TokenKind::RParen, "expected ')'")?;
                    Ok(expr)
                }
            }
            _ => Err(ParseError {
                message: format!("unexpected token {:?} in expression", tok.kind),
                span: tok.span,
            }),
        }
    }
}
