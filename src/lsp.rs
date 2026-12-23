use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::{self, BufRead, BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};

use crate::ast::{FnDecl, ParamMode, Stmt, TopItem};
use crate::checker::{CheckedProject, Checker};
use crate::module::{load_project_with_overrides, ProjectGraph};
use crate::token::Span;
use crate::types::{FnSig, Type};

// ---------------------------------------------------------------------------
// Minimal std-only JSON value + parser + serializer
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Arr(Vec<Json>),
    Obj(BTreeMap<String, Json>),
}

impl Json {
    pub fn obj(pairs: Vec<(&str, Json)>) -> Json {
        let mut m = BTreeMap::new();
        for (k, v) in pairs {
            m.insert(k.to_string(), v);
        }
        Json::Obj(m)
    }

    pub fn get(&self, k: &str) -> Option<&Json> {
        match self {
            Json::Obj(m) => m.get(k),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Json::Str(s) => Some(s.as_str()),
            _ => None,
        }
    }

    pub fn as_usize(&self) -> Option<usize> {
        match self {
            Json::Num(n) if *n >= 0.0 => Some(*n as usize),
            _ => None,
        }
    }

    pub fn to_json_string(&self) -> String {
        let mut out = String::new();
        self.write_to(&mut out);
        out
    }

    fn write_to(&self, out: &mut String) {
        match self {
            Json::Null => out.push_str("null"),
            Json::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            Json::Num(n) => {
                if n.fract() == 0.0 && *n >= (i64::MIN as f64) && *n <= (i64::MAX as f64) {
                    out.push_str(&format!("{}", *n as i64));
                } else {
                    out.push_str(&format!("{}", n));
                }
            }
            Json::Str(s) => write_escaped_str(s, out),
            Json::Arr(items) => {
                out.push('[');
                for (i, it) in items.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    it.write_to(out);
                }
                out.push(']');
            }
            Json::Obj(map) => {
                out.push('{');
                for (i, (k, v)) in map.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    write_escaped_str(k, out);
                    out.push(':');
                    v.write_to(out);
                }
                out.push('}');
            }
        }
    }
}

fn write_escaped_str(s: &str, out: &mut String) {
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

struct JsonParser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> JsonParser<'a> {
    fn new(s: &'a str) -> Self {
        Self {
            bytes: s.as_bytes(),
            pos: 0,
        }
    }

    fn skip_ws(&mut self) {
        while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_whitespace() {
            self.pos += 1;
        }
    }

    fn peek(&mut self) -> Option<u8> {
        self.skip_ws();
        self.bytes.get(self.pos).copied()
    }

    fn parse_value(&mut self) -> Result<Json, String> {
        let Some(b) = self.peek() else {
            return Err("unexpected EOF in json".into());
        };
        match b {
            b'{' => self.parse_obj(),
            b'[' => self.parse_arr(),
            b'"' => Ok(Json::Str(self.parse_str()?)),
            b't' => {
                if self.bytes[self.pos..].starts_with(b"true") {
                    self.pos += 4;
                    Ok(Json::Bool(true))
                } else {
                    Err("invalid literal".into())
                }
            }
            b'f' => {
                if self.bytes[self.pos..].starts_with(b"false") {
                    self.pos += 5;
                    Ok(Json::Bool(false))
                } else {
                    Err("invalid literal".into())
                }
            }
            b'n' => {
                if self.bytes[self.pos..].starts_with(b"null") {
                    self.pos += 4;
                    Ok(Json::Null)
                } else {
                    Err("invalid literal".into())
                }
            }
            b'-' | b'0'..=b'9' => self.parse_num(),
            other => Err(format!("unexpected byte '{}'", other as char)),
        }
    }

    fn parse_obj(&mut self) -> Result<Json, String> {
        self.pos += 1; // '{'
        let mut map = BTreeMap::new();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Ok(Json::Obj(map));
        }
        loop {
            self.skip_ws();
            let k = self.parse_str()?;
            if self.peek() != Some(b':') {
                return Err("expected ':' in json object".into());
            }
            self.pos += 1;
            let v = self.parse_value()?;
            map.insert(k, v);
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b'}') => {
                    self.pos += 1;
                    break;
                }
                _ => return Err("expected ',' or '}' in json object".into()),
            }
        }
        Ok(Json::Obj(map))
    }

    fn parse_arr(&mut self) -> Result<Json, String> {
        self.pos += 1; // '['
        let mut items = Vec::new();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Ok(Json::Arr(items));
        }
        loop {
            items.push(self.parse_value()?);
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b']') => {
                    self.pos += 1;
                    break;
                }
                _ => return Err("expected ',' or ']' in json array".into()),
            }
        }
        Ok(Json::Arr(items))
    }

    fn parse_str(&mut self) -> Result<String, String> {
        if self.bytes.get(self.pos) != Some(&b'"') {
            return Err("expected '\"'".into());
        }
        self.pos += 1;
        let mut out = String::new();
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            if b == b'"' {
                self.pos += 1;
                return Ok(out);
            }
            if b == b'\\' {
                self.pos += 1;
                let esc = *self.bytes.get(self.pos).ok_or("eof in escape")?;
                self.pos += 1;
                match esc {
                    b'"' => out.push('"'),
                    b'\\' => out.push('\\'),
                    b'/' => out.push('/'),
                    b'n' => out.push('\n'),
                    b'r' => out.push('\r'),
                    b't' => out.push('\t'),
                    b'b' => out.push('\x08'),
                    b'f' => out.push('\x0c'),
                    b'u' => {
                        let code = self.parse_hex4()?;
                        if let Some(c) = char::from_u32(code) {
                            out.push(c);
                        }
                    }
                    _ => out.push(esc as char),
                }
            } else if b < 0x80 {
                out.push(b as char);
                self.pos += 1;
            } else {
                let s = std::str::from_utf8(&self.bytes[self.pos..])
                    .map_err(|e| e.to_string())?;
                let c = s.chars().next().ok_or("utf8 eof")?;
                out.push(c);
                self.pos += c.len_utf8();
            }
        }
        Err("unterminated json string".into())
    }

    fn parse_hex4(&mut self) -> Result<u32, String> {
        if self.pos + 4 > self.bytes.len() {
            return Err("short \\uXXXX escape".into());
        }
        let s = std::str::from_utf8(&self.bytes[self.pos..self.pos + 4])
            .map_err(|e| e.to_string())?;
        self.pos += 4;
        u32::from_str_radix(s, 16).map_err(|e| e.to_string())
    }

    fn parse_num(&mut self) -> Result<Json, String> {
        let start = self.pos;
        if self.bytes[self.pos] == b'-' {
            self.pos += 1;
        }
        while self.pos < self.bytes.len()
            && matches!(
                self.bytes[self.pos],
                b'0'..=b'9' | b'.' | b'e' | b'E' | b'+' | b'-'
            )
        {
            self.pos += 1;
        }
        let s = std::str::from_utf8(&self.bytes[start..self.pos]).map_err(|e| e.to_string())?;
        let v: f64 = s.parse().map_err(|e: std::num::ParseFloatError| e.to_string())?;
        Ok(Json::Num(v))
    }
}

pub fn parse_json(s: &str) -> Result<Json, String> {
    JsonParser::new(s).parse_value()
}

// ---------------------------------------------------------------------------
// LSP framing + URI conversion
// ---------------------------------------------------------------------------

pub fn read_lsp_message<R: BufRead>(reader: &mut R) -> io::Result<Option<Json>> {
    let mut content_len: Option<usize> = None;
    loop {
        let mut line = String::new();
        let n = reader.read_line(&mut line)?;
        if n == 0 {
            return Ok(None);
        }
        let trimmed = line.trim_end_matches(&['\r', '\n'][..]);
        if trimmed.is_empty() {
            break;
        }
        if let Some(rest) = trimmed.strip_prefix("Content-Length:") {
            content_len = rest.trim().parse::<usize>().ok();
        }
    }
    let len = content_len.ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "missing Content-Length"))?;
    let mut buf = vec![0u8; len];
    reader.read_exact(&mut buf)?;
    let s = String::from_utf8(buf)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    let j = parse_json(&s).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    Ok(Some(j))
}

pub fn write_lsp_message<W: Write>(writer: &mut W, msg: &Json) -> io::Result<()> {
    let body = msg.to_json_string();
    write!(writer, "Content-Length: {}\r\n\r\n{}", body.len(), body)?;
    writer.flush()
}

fn uri_to_path(uri: &str) -> PathBuf {
    let raw = uri.strip_prefix("file://").unwrap_or(uri);
    let mut bytes = Vec::with_capacity(raw.len());
    let b = raw.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(h) = std::str::from_utf8(&b[i + 1..i + 3]) {
                if let Ok(val) = u8::from_str_radix(h, 16) {
                    bytes.push(val);
                    i += 3;
                    continue;
                }
            }
        }
        bytes.push(b[i]);
        i += 1;
    }
    let s = String::from_utf8_lossy(&bytes).into_owned();
    fs::canonicalize(&s).unwrap_or_else(|_| PathBuf::from(s))
}

fn path_to_uri(path: &Path) -> String {
    let canon = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let s = canon.to_string_lossy().replace('\\', "/");
    let mut encoded = String::from("file://");
    if !s.starts_with('/') {
        encoded.push('/');
    }
    for ch in s.chars() {
        if ch == ' ' {
            encoded.push_str("%20");
        } else {
            encoded.push(ch);
        }
    }
    encoded
}

// ---------------------------------------------------------------------------
// LSP State & Analysis Engine
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct DiagnosticItem {
    pub path: PathBuf,
    pub line: usize, // 1-based
    pub col: usize,  // 1-based
    pub message: String,
}

#[derive(Default)]
pub struct LspState {
    pub open_docs: HashMap<PathBuf, String>,
    pub last_good: HashMap<PathBuf, (ProjectGraph, CheckedProject)>,
    pub published_paths: Vec<PathBuf>,
}

impl LspState {
    pub fn update_doc(&mut self, uri: &str, text: String) -> Vec<(PathBuf, Vec<DiagnosticItem>)> {
        let path = uri_to_path(uri);
        self.open_docs.insert(path.clone(), text);
        self.analyze(&path)
    }

    pub fn close_doc(&mut self, uri: &str) -> Vec<(PathBuf, Vec<DiagnosticItem>)> {
        let path = uri_to_path(uri);
        self.open_docs.remove(&path);
        vec![(path, Vec::new())]
    }

    pub fn analyze(&mut self, entry: &Path) -> Vec<(PathBuf, Vec<DiagnosticItem>)> {
        let mut results: HashMap<PathBuf, Vec<DiagnosticItem>> = HashMap::new();
        for p in &self.published_paths {
            results.insert(p.clone(), Vec::new());
        }
        results.insert(entry.to_path_buf(), Vec::new());

        match load_project_with_overrides(entry, &self.open_docs) {
            Err(e) => {
                let target = fs::canonicalize(&e.path).unwrap_or(e.path);
                results
                    .entry(target.clone())
                    .or_default()
                    .push(DiagnosticItem {
                        path: target,
                        line: e.line.max(1),
                        col: e.col.max(1),
                        message: e.message,
                    });
            }
            Ok(graph) => match Checker::check_project(&graph) {
                Err((m_idx, te)) => {
                    let target = fs::canonicalize(&graph.modules[m_idx].path)
                        .unwrap_or_else(|_| graph.modules[m_idx].path.clone());
                    results
                        .entry(target.clone())
                        .or_default()
                        .push(DiagnosticItem {
                            path: target,
                            line: te.span.line.max(1),
                            col: te.span.col.max(1),
                            message: te.message,
                        });
                }
                Ok(checked) => {
                    for m in &graph.modules {
                        let p = fs::canonicalize(&m.path).unwrap_or_else(|_| m.path.clone());
                        results.entry(p).or_default();
                    }
                    self.last_good
                        .insert(entry.to_path_buf(), (graph, checked));
                }
            },
        }

        self.published_paths = results.keys().cloned().collect();
        results.into_iter().collect()
    }

    fn get_or_check(&mut self, path: &Path) -> Option<&(ProjectGraph, CheckedProject)> {
        if !self.last_good.contains_key(path) {
            let _ = self.analyze(path);
        }
        self.last_good.get(path)
    }

    pub fn hover(&mut self, uri: &str, line0: usize, col0: usize) -> Option<String> {
        let path = uri_to_path(uri);
        let text = self
            .open_docs
            .get(&path)
            .cloned()
            .or_else(|| fs::read_to_string(&path).ok())?;
        let word_info = word_at_position(&text, line0, col0)?;
        let line1 = line0 + 1;
        let col1 = word_info.start_col0 + 1;

        let (graph, checked) = self.get_or_check(&path)?;
        let entry_idx = checked.entry_idx;
        let mod_checked = &checked.modules[entry_idx];

        // 1. Check module-qualified alias.member
        if let Some(alias) = &word_info.qualifier {
            if let Some(&dep_idx) = mod_checked.imports.get(alias) {
                if let Some(sig) = checked.modules[dep_idx].functions.get(&word_info.word) {
                    return Some(format_fn_sig_md(&word_info.word, sig));
                }
                if let Some(st) = checked.all_structs.get(&(dep_idx, word_info.word.clone())) {
                    return Some(format_struct_md(st));
                }
                if let Some(en) = checked.all_enums.get(&(dep_idx, word_info.word.clone())) {
                    return Some(format_enum_md(en));
                }
            }
        }

        // 2. Exact variable binding or top-level function / struct / enum / trait signature
        if let Some(ty) = mod_checked.var_types.get(&(line1, col1)) {
            return Some(format!(
                "```elang\n{}: {}\n```",
                word_info.word,
                ty.display_name()
            ));
        }
        if let Some(sig) = mod_checked.functions.get(&word_info.word) {
            return Some(format_fn_sig_md(&word_info.word, sig));
        }
        if let Some(st) = checked
            .all_structs
            .get(&(entry_idx, word_info.word.clone()))
        {
            return Some(format_struct_md(st));
        }
        if let Some(en) = checked
            .all_enums
            .get(&(entry_idx, word_info.word.clone()))
        {
            return Some(format_enum_md(en));
        }
        if let Some(tr) = checked
            .all_traits
            .get(&(entry_idx, word_info.word.clone()))
        {
            return Some(format!("```elang\ntrait {}\n```", tr.name));
        }

        // 3. Expression type at exact span (if not a named decl above)
        if let Some(ty) = mod_checked.expr_types.get(&(line1, col1)) {
            return Some(format!(
                "```elang\n{}: {}\n```",
                word_info.word,
                ty.display_name()
            ));
        }

        // 4. Local let/param lookup in lexical AST near line
        if let Some(local_ty) = lookup_local_type_near_line(
            &graph.modules[entry_idx].program,
            mod_checked,
            &word_info.word,
            line1,
        ) {
            return Some(format!(
                "```elang\n{}: {}\n```",
                word_info.word,
                local_ty.display_name()
            ));
        }

        // 5. Builtin / type description
        builtin_hover_doc(&word_info.word)
    }

    pub fn definition(&mut self, uri: &str, line0: usize, col0: usize) -> Option<(PathBuf, Span)> {
        let path = uri_to_path(uri);
        let text = self
            .open_docs
            .get(&path)
            .cloned()
            .or_else(|| fs::read_to_string(&path).ok())?;
        let word_info = word_at_position(&text, line0, col0)?;
        let line1 = line0 + 1;

        let (graph, checked) = self.get_or_check(&path)?;
        let entry_idx = checked.entry_idx;
        let mod_checked = &checked.modules[entry_idx];

        // Module-qualified jump: alias.sym
        if let Some(alias) = &word_info.qualifier {
            if let Some(&dep_idx) = mod_checked.imports.get(alias) {
                if let Some(sp) = find_top_item_span(&graph.modules[dep_idx].program, &word_info.word)
                {
                    return Some((graph.modules[dep_idx].path.clone(), sp));
                }
            }
            // Also check method/field definition on receiver's struct
            if let Some(recv_ty) = lookup_local_type_near_line(
                &graph.modules[entry_idx].program,
                mod_checked,
                alias,
                line1,
            ) {
                if let Type::Struct { module_idx, name } = recv_ty {
                    if let Some(sp) = find_struct_member_span(
                        &graph.modules[module_idx].program,
                        &name,
                        &word_info.word,
                    ) {
                        return Some((graph.modules[module_idx].path.clone(), sp));
                    }
                }
            }
        }

        // Import alias -> jump to start of imported file
        if let Some(&dep_idx) = mod_checked.imports.get(&word_info.word) {
            return Some((graph.modules[dep_idx].path.clone(), Span::new(1, 1)));
        }

        // Local declaration in enclosing fn or top-level statements
        if let Some(sp) =
            find_local_decl_span(&graph.modules[entry_idx].program, &word_info.word, line1)
        {
            return Some((graph.modules[entry_idx].path.clone(), sp));
        }

        // Top-level item in current module
        if let Some(sp) = find_top_item_span(&graph.modules[entry_idx].program, &word_info.word) {
            return Some((graph.modules[entry_idx].path.clone(), sp));
        }

        None
    }

    pub fn completion(&mut self, uri: &str, line0: usize, col0: usize) -> Vec<CompletionItem> {
        let path = uri_to_path(uri);
        let text = self
            .open_docs
            .get(&path)
            .cloned()
            .or_else(|| fs::read_to_string(&path).ok())
            .unwrap_or_default();
        let line1 = line0 + 1;

        let line_str = text.lines().nth(line0).unwrap_or("");
        let byte_col = char_idx_to_byte_idx(line_str, col0);
        let before = &line_str[..byte_col];

        // Check if completing after '.' (e.g. `ch.` or `obj.tr`)
        if let Some(dot_pos) = before.rfind('.') {
            let after_dot = &before[dot_pos + 1..];
            if after_dot.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                let prefix = extract_trailing_ident(&before[..dot_pos]);
                if !prefix.is_empty() {
                    if let Some((graph, checked)) = self.get_or_check(&path) {
                        return complete_dot_member(graph, checked, &prefix, line1);
                    }
                    return default_dot_completions();
                }
            }
        }

        let mut items = Vec::new();
        for kw in [
            "let", "set", "fn", "async", "await", "return", "if", "else", "match", "case",
            "repeat", "in", "break", "continue", "struct", "enum", "trait", "with", "spawn",
            "arena", "unsafe", "extern", "use", "end", "writeln", "write", "ok", "err", "mut",
            "take", "read", "and", "or", "not", "true", "false",
        ] {
            items.push(CompletionItem::new(kw, 14, "keyword"));
        }
        for ty in [
            "int", "i8", "i16", "i32", "u8", "u16", "u32", "u64", "f32", "f64", "bool", "str",
            "list", "array", "map", "ptr", "Result", "Thread", "Future", "Chan", "Mutex",
            "RwLock", "Fn", "bytes", "void",
        ] {
            items.push(CompletionItem::new(ty, 25, "type"));
        }
        for (bfn, sig) in [
            ("read_file", "fn Result[str] read_file(str path)"),
            ("write_file", "fn Result[bool] write_file(str path, str content)"),
            ("ask", "fn str|T|Result[T] ask(str prompt?)"),
            ("args", "fn list[str] args()"),
            ("env", "fn Result[str] env(str name)"),
            ("exit", "fn exit(int code)"),
            ("sleep_ms", "fn sleep_ms(int ms)"),
            ("abs", "fn num abs(num x)"),
            ("min", "fn num min(num a, num b)"),
            ("max", "fn num max(num a, num b)"),
            ("sqrt", "fn f64 sqrt(f64 x)"),
            ("pow", "fn f64 pow(f64 base, f64 exp)"),
            ("floor", "fn f64 floor(f64 x)"),
            ("ceil", "fn f64 ceil(f64 x)"),
            ("round", "fn f64 round(f64 x)"),
            ("tcp_listen", "fn Result[int] tcp_listen(str host, int port)"),
            ("tcp_local_port", "fn Result[int] tcp_local_port(int fd)"),
            ("tcp_accept", "fn Result[int] tcp_accept(int fd)"),
            ("tcp_connect", "fn Result[int] tcp_connect(str host, int port)"),
            ("tcp_send", "fn Result[int] tcp_send(int fd, str data)"),
            ("tcp_recv", "fn Result[str] tcp_recv(int fd, int max_bytes)"),
            ("tcp_close", "fn tcp_close(int fd)"),
        ] {
            items.push(CompletionItem::new(bfn, 3, sig));
        }

        if let Some((graph, checked)) = self.get_or_check(&path) {
            let entry_idx = checked.entry_idx;
            let mc = &checked.modules[entry_idx];
            for (fname, sig) in &mc.functions {
                if !fname.contains("__") {
                    items.push(CompletionItem::new(
                        fname,
                        3,
                        &format_fn_sig_plain(fname, sig),
                    ));
                }
            }
            for ((mi, sname), st) in &checked.all_structs {
                if *mi == entry_idx && !sname.contains("__") {
                    items.push(CompletionItem::new(
                        sname,
                        22,
                        &format!("struct {} ({} fields)", st.name, st.fields.len()),
                    ));
                }
            }
            for ((mi, ename), en) in &checked.all_enums {
                if *mi == entry_idx && !ename.contains("__") {
                    items.push(CompletionItem::new(
                        ename,
                        13,
                        &format!("enum {} ({} variants)", en.name, en.variants.len()),
                    ));
                }
            }
            for alias in mc.imports.keys() {
                items.push(CompletionItem::new(alias, 9, "module"));
            }
            for (vname, vty) in collect_locals_near_line(
                &graph.modules[entry_idx].program,
                mc,
                line1,
            ) {
                items.push(CompletionItem::new(&vname, 6, &vty.display_name()));
            }
        }

        items
    }
}

#[derive(Debug, Clone)]
pub struct CompletionItem {
    pub label: String,
    pub kind: usize,
    pub detail: String,
}

impl CompletionItem {
    fn new(label: &str, kind: usize, detail: &str) -> Self {
        Self {
            label: label.to_string(),
            kind,
            detail: detail.to_string(),
        }
    }
}

// ---------------------------------------------------------------------------
// Text + AST inspection helpers
// ---------------------------------------------------------------------------

struct WordAt {
    word: String,
    start_col0: usize,
    qualifier: Option<String>,
}

fn char_idx_to_byte_idx(s: &str, char_idx: usize) -> usize {
    s.char_indices()
        .nth(char_idx)
        .map(|(i, _)| i)
        .unwrap_or(s.len())
}

fn word_at_position(text: &str, line0: usize, col0: usize) -> Option<WordAt> {
    let line = text.lines().nth(line0)?;
    let chars: Vec<char> = line.chars().collect();
    if chars.is_empty() {
        return None;
    }
    let idx = col0.min(chars.len() - 1);
    let is_word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    if !is_word(chars[idx]) {
        if idx > 0 && is_word(chars[idx - 1]) {
            return word_at_position(text, line0, idx - 1);
        }
        return None;
    }
    let mut start = idx;
    while start > 0 && is_word(chars[start - 1]) {
        start -= 1;
    }
    let mut end = idx + 1;
    while end < chars.len() && is_word(chars[end]) {
        end += 1;
    }
    let word: String = chars[start..end].iter().collect();
    let qualifier = if start >= 2 && chars[start - 1] == '.' && is_word(chars[start - 2]) {
        let mut qstart = start - 2;
        while qstart > 0 && is_word(chars[qstart - 1]) {
            qstart -= 1;
        }
        Some(chars[qstart..start - 1].iter().collect())
    } else {
        None
    };
    Some(WordAt {
        word,
        start_col0: start,
        qualifier,
    })
}

fn extract_trailing_ident(s: &str) -> String {
    let mut rev = Vec::new();
    for c in s.chars().rev() {
        if c.is_ascii_alphanumeric() || c == '_' {
            rev.push(c);
        } else {
            break;
        }
    }
    rev.into_iter().rev().collect()
}

fn format_fn_sig_plain(name: &str, sig: &FnSig) -> String {
    let prefix = if sig.is_async {
        "async fn "
    } else if sig.is_extern {
        "extern fn "
    } else {
        "fn "
    };
    let ret = if sig.return_type == Type::Void {
        String::new()
    } else {
        format!("{} ", sig.return_type.display_name())
    };
    let params: Vec<String> = sig
        .params
        .iter()
        .map(|(pn, mode, ty)| {
            let m = match mode {
                ParamMode::Read => "",
                ParamMode::Mut => "mut ",
                ParamMode::Take => "take ",
            };
            format!("{}{} {}", m, ty.display_name(), pn)
        })
        .collect();
    format!("{}{}{}({})", prefix, ret, name, params.join(", "))
}

fn format_fn_sig_md(name: &str, sig: &FnSig) -> String {
    format!("```elang\n{}\n```", format_fn_sig_plain(name, sig))
}

fn format_struct_md(st: &crate::types::StructInfo) -> String {
    let mut lines = vec![format!("struct {}", st.name)];
    for (fnm, fty) in &st.fields {
        lines.push(format!("    {} {}", fty.display_name(), fnm));
    }
    for ms in &st.methods {
        lines.push(format!("    fn {} {}(...)", ms.return_type.display_name(), ms.name));
    }
    lines.push("end".into());
    format!("```elang\n{}\n```", lines.join("\n"))
}

fn format_enum_md(en: &crate::types::EnumInfo) -> String {
    let mut lines = vec![format!("enum {}", en.name)];
    for v in &en.variants {
        if v.fields.is_empty() {
            lines.push(format!("    {}", v.name));
        } else {
            let fs: Vec<String> = v
                .fields
                .iter()
                .map(|(fnm, fty)| format!("{} {}", fty.display_name(), fnm))
                .collect();
            lines.push(format!("    {}({})", v.name, fs.join(", ")));
        }
    }
    lines.push("end".into());
    format!("```elang\n{}\n```", lines.join("\n"))
}

fn builtin_hover_doc(word: &str) -> Option<String> {
    let doc = match word {
        "Chan" => "```elang\nChan[T]() | Chan[T](int capacity)\n```\nThread-safe typed MPMC channel with `.send()`, `.recv()`, `.try_recv()`, `.close()`.",
        "Mutex" => "```elang\nMutex[T](T init)\n```\nThread-safe mutual exclusion lock with `.lock((mut x) => ...)`, `.get()`, `.set()`.",
        "RwLock" => "```elang\nRwLock[T](T init)\n```\nThread-safe readers-writer lock with `.read((x) => ...)`, `.write((mut x) => ...)`, `.get()`, `.set()`.",
        "Future" => "```elang\nFuture[T]\n```\nHandle returned by calling an `async fn`. Use `await fut` to wait and extract `T`.",
        "Result" => "```elang\nResult[T]\n```\nSuccess (`ok(val)`) or error (`err(msg)`). Unwrap/propagate with `?`, `.is_ok()`, `.unwrap()`, `.error()`.",
        "async" => "Marks a function as asynchronous (`async fn Ret name(...)`), returning `Future[Ret]` concurrently when called.",
        "await" => "Waits for a `Future[T]` to finish and yields its `T` value.",
        _ => return None,
    };
    Some(doc.to_string())
}

fn collect_locals_in_stmts(
    stmts: &[Stmt],
    mod_checked: &crate::checker::CheckedModule,
    target_line: usize,
    out: &mut HashMap<String, Type>,
) {
    for s in stmts {
        match s {
            Stmt::Let { name, span, .. } if span.line <= target_line => {
                if let Some(ty) = mod_checked.var_types.get(&(span.line, span.col)) {
                    out.insert(name.clone(), ty.clone());
                }
            }
            Stmt::RepeatIn { var, val_var, body, span, .. } => {
                if span.line <= target_line {
                    if let Some(ty) = mod_checked.var_types.get(&(span.line, span.col)) {
                        out.insert(var.clone(), ty.clone());
                    }
                    if let Some(vv) = val_var {
                        out.entry(vv.clone()).or_insert(Type::Int);
                    }
                }
                collect_locals_in_stmts(body, mod_checked, target_line, out);
            }
            Stmt::If { then_body, else_body, .. } => {
                collect_locals_in_stmts(then_body, mod_checked, target_line, out);
                collect_locals_in_stmts(else_body, mod_checked, target_line, out);
            }
            Stmt::Match { cases, else_body, .. } => {
                for c in cases {
                    collect_locals_in_stmts(&c.body, mod_checked, target_line, out);
                }
                collect_locals_in_stmts(else_body, mod_checked, target_line, out);
            }
            Stmt::RepeatWhile { body, .. }
            | Stmt::Arena { body, .. }
            | Stmt::Unsafe { body, .. } => {
                collect_locals_in_stmts(body, mod_checked, target_line, out);
            }
            _ => {}
        }
    }
}

fn enclosing_fn<'a>(prog: &'a crate::ast::Program, line: usize) -> Option<&'a FnDecl> {
    let mut best: Option<&FnDecl> = None;
    for item in &prog.items {
        if let TopItem::Fn(f) = item {
            if f.span.line <= line {
                best = Some(f);
            }
        }
    }
    best
}

fn collect_locals_near_line(
    prog: &crate::ast::Program,
    mod_checked: &crate::checker::CheckedModule,
    line: usize,
) -> HashMap<String, Type> {
    let mut map = HashMap::new();
    for item in &prog.items {
        if let TopItem::Stmt(s) = item {
            collect_locals_in_stmts(std::slice::from_ref(s), mod_checked, line, &mut map);
        }
    }
    if let Some(f) = enclosing_fn(prog, line) {
        if let Some(sig) = mod_checked.functions.get(&f.name) {
            for (pn, _, pt) in &sig.params {
                map.insert(pn.clone(), pt.clone());
            }
        }
        collect_locals_in_stmts(&f.body, mod_checked, line, &mut map);
    }
    map
}

fn lookup_local_type_near_line(
    prog: &crate::ast::Program,
    mod_checked: &crate::checker::CheckedModule,
    name: &str,
    line: usize,
) -> Option<Type> {
    collect_locals_near_line(prog, mod_checked, line)
        .get(name)
        .cloned()
}

fn find_local_decl_in_stmts(stmts: &[Stmt], name: &str, before_line: usize) -> Option<Span> {
    for s in stmts {
        match s {
            Stmt::Let { name: ln, span, .. } if ln == name && span.line <= before_line => {
                return Some(*span);
            }
            Stmt::RepeatIn { var, body, span, .. } => {
                if var == name && span.line <= before_line {
                    return Some(*span);
                }
                if let Some(sp) = find_local_decl_in_stmts(body, name, before_line) {
                    return Some(sp);
                }
            }
            Stmt::If { then_body, else_body, .. } => {
                if let Some(sp) = find_local_decl_in_stmts(then_body, name, before_line)
                    .or_else(|| find_local_decl_in_stmts(else_body, name, before_line))
                {
                    return Some(sp);
                }
            }
            Stmt::Match { cases, else_body, .. } => {
                for c in cases {
                    if let Some(sp) = find_local_decl_in_stmts(&c.body, name, before_line) {
                        return Some(sp);
                    }
                }
                if let Some(sp) = find_local_decl_in_stmts(else_body, name, before_line) {
                    return Some(sp);
                }
            }
            Stmt::RepeatWhile { body, .. }
            | Stmt::Arena { body, .. }
            | Stmt::Unsafe { body, .. } => {
                if let Some(sp) = find_local_decl_in_stmts(body, name, before_line) {
                    return Some(sp);
                }
            }
            _ => {}
        }
    }
    None
}

fn find_local_decl_span(prog: &crate::ast::Program, name: &str, line: usize) -> Option<Span> {
    if let Some(f) = enclosing_fn(prog, line) {
        for p in &f.params {
            if p.name == name {
                return Some(p.span);
            }
        }
        if let Some(sp) = find_local_decl_in_stmts(&f.body, name, line) {
            return Some(sp);
        }
    }
    for item in &prog.items {
        if let TopItem::Stmt(s) = item {
            if let Some(sp) = find_local_decl_in_stmts(std::slice::from_ref(s), name, line) {
                return Some(sp);
            }
        }
    }
    None
}

fn find_top_item_span(prog: &crate::ast::Program, name: &str) -> Option<Span> {
    for item in &prog.items {
        match item {
            TopItem::Fn(f) if f.name == name => return Some(f.span),
            TopItem::ExternFn(ef) if ef.name == name => return Some(ef.span),
            TopItem::Struct(s) if s.name == name => return Some(s.span),
            TopItem::Enum(e) if e.name == name => return Some(e.span),
            TopItem::Trait(t) if t.name == name => return Some(t.span),
            _ => {}
        }
    }
    None
}

fn find_struct_member_span(prog: &crate::ast::Program, struct_name: &str, member: &str) -> Option<Span> {
    for item in &prog.items {
        if let TopItem::Struct(s) = item {
            if s.name == struct_name {
                for f in &s.fields {
                    if f.name == member {
                        return Some(f.span);
                    }
                }
                for m in &s.methods {
                    if m.name == member {
                        return Some(m.span);
                    }
                }
            }
        }
    }
    None
}

fn complete_dot_member(
    graph: &ProjectGraph,
    checked: &CheckedProject,
    prefix: &str,
    line1: usize,
) -> Vec<CompletionItem> {
    let entry_idx = checked.entry_idx;
    let mc = &checked.modules[entry_idx];

    // 1. Module alias completions
    if let Some(&dep_idx) = mc.imports.get(prefix) {
        let mut out = Vec::new();
        for (fname, sig) in &checked.modules[dep_idx].functions {
            if !fname.contains("__") {
                out.push(CompletionItem::new(
                    fname,
                    3,
                    &format_fn_sig_plain(fname, sig),
                ));
            }
        }
        for ((mi, sname), _) in &checked.all_structs {
            if *mi == dep_idx && !sname.contains("__") {
                out.push(CompletionItem::new(sname, 22, "struct"));
            }
        }
        for ((mi, ename), _) in &checked.all_enums {
            if *mi == dep_idx && !ename.contains("__") {
                out.push(CompletionItem::new(ename, 13, "enum"));
            }
        }
        return out;
    }

    // 2. Enum variant completions
    if let Some(en) = checked.all_enums.get(&(entry_idx, prefix.to_string())) {
        return en
            .variants
            .iter()
            .map(|v| CompletionItem::new(&v.name, 20, &format!("{}.{}", en.name, v.name)))
            .collect();
    }

    // 3. Receiver variable type completions
    if let Some(ty) = lookup_local_type_near_line(&graph.modules[entry_idx].program, mc, prefix, line1) {
        return match ty {
            Type::Chan(_) => vec![
                CompletionItem::new("send", 2, "fn bool send(T val)"),
                CompletionItem::new("recv", 2, "fn Result[T] recv()"),
                CompletionItem::new("try_recv", 2, "fn Result[T] try_recv()"),
                CompletionItem::new("close", 2, "fn close()"),
            ],
            Type::Mutex(_) => vec![
                CompletionItem::new("lock", 2, "fn R lock((mut T) => R)"),
                CompletionItem::new("get", 2, "fn T get()"),
                CompletionItem::new("set", 2, "fn set(T val)"),
            ],
            Type::RwLock(_) => vec![
                CompletionItem::new("read", 2, "fn R read((T) => R)"),
                CompletionItem::new("write", 2, "fn R write((mut T) => R)"),
                CompletionItem::new("get", 2, "fn T get()"),
                CompletionItem::new("set", 2, "fn set(T val)"),
            ],
            Type::Thread(_) => vec![CompletionItem::new("join", 2, "fn T join()")],
            Type::Result(_) => vec![
                CompletionItem::new("is_ok", 2, "fn bool is_ok()"),
                CompletionItem::new("unwrap", 2, "fn T unwrap()"),
                CompletionItem::new("error", 2, "fn str error()"),
            ],
            Type::List(_) => vec![
                CompletionItem::new("len", 2, "fn int len()"),
                CompletionItem::new("push", 2, "fn push(T val)"),
                CompletionItem::new("pop", 2, "fn T pop()"),
            ],
            Type::Map(_, _) => vec![
                CompletionItem::new("len", 2, "fn int len()"),
                CompletionItem::new("contains", 2, "fn bool contains(K key)"),
                CompletionItem::new("get", 2, "fn Result[V] get(K key)"),
                CompletionItem::new("remove", 2, "fn bool remove(K key)"),
                CompletionItem::new("keys", 2, "fn list[K] keys()"),
                CompletionItem::new("values", 2, "fn list[V] values()"),
            ],
            Type::Array(_, _) => vec![CompletionItem::new("len", 2, "fn int len()")],
            Type::Str => vec![
                CompletionItem::new("len", 2, "fn int len()"),
                CompletionItem::new("trim", 2, "fn str trim()"),
                CompletionItem::new("split", 2, "fn list[str] split(str sep)"),
                CompletionItem::new("contains", 2, "fn bool contains(str sub)"),
                CompletionItem::new("starts_with", 2, "fn bool starts_with(str pre)"),
                CompletionItem::new("ends_with", 2, "fn bool ends_with(str suf)"),
                CompletionItem::new("slice", 2, "fn str slice(int start, int end)"),
                CompletionItem::new("to_int", 2, "fn Result[int] to_int()"),
            ],
            Type::Ptr(_) => vec![
                CompletionItem::new("read", 2, "fn T read()"),
                CompletionItem::new("write", 2, "fn write(T val)"),
                CompletionItem::new("offset", 2, "fn ptr[T] offset(int n)"),
            ],
            Type::Arena => vec![
                CompletionItem::new("bytes", 2, "fn bytes bytes(int len)"),
                CompletionItem::new("reset", 2, "fn reset()"),
            ],
            Type::Struct { module_idx, name } => {
                let mut out = Vec::new();
                if let Some(st) = checked.all_structs.get(&(module_idx, name)) {
                    for (fnm, fty) in &st.fields {
                        out.push(CompletionItem::new(fnm, 5, &fty.display_name()));
                    }
                    for ms in &st.methods {
                        out.push(CompletionItem::new(
                            &ms.name,
                            2,
                            &format!("fn {} {}(...)", ms.return_type.display_name(), ms.name),
                        ));
                    }
                }
                out
            }
            _ => default_dot_completions(),
        };
    }

    default_dot_completions()
}

fn default_dot_completions() -> Vec<CompletionItem> {
    vec![
        CompletionItem::new("len", 2, "fn int len()"),
        CompletionItem::new("trim", 2, "fn str trim()"),
        CompletionItem::new("is_ok", 2, "fn bool is_ok()"),
        CompletionItem::new("unwrap", 2, "fn T unwrap()"),
        CompletionItem::new("send", 2, "fn bool send(val)"),
        CompletionItem::new("recv", 2, "fn Result[T] recv()"),
        CompletionItem::new("lock", 2, "fn lock((mut x) => ...)"),
        CompletionItem::new("read", 2, "fn read((x) => ...)"),
        CompletionItem::new("write", 2, "fn write((mut x) => ...)"),
    ]
}

// ---------------------------------------------------------------------------
// LSP stdio loop
// ---------------------------------------------------------------------------

fn publish_diags<W: Write>(writer: &mut W, items: Vec<(PathBuf, Vec<DiagnosticItem>)>) -> io::Result<()> {
    for (path, diags) in items {
        let diag_json: Vec<Json> = diags
            .into_iter()
            .map(|d| {
                let l0 = d.line.saturating_sub(1);
                let c0 = d.col.saturating_sub(1);
                let range = Json::obj(vec![
                    ("start", Json::obj(vec![("line", Json::Num(l0 as f64)), ("character", Json::Num(c0 as f64))])),
                    ("end", Json::obj(vec![("line", Json::Num(l0 as f64)), ("character", Json::Num((c0 + 1) as f64))])),
                ]);
                Json::obj(vec![
                    ("range", range),
                    ("severity", Json::Num(1.0)),
                    ("source", Json::Str("elang".into())),
                    ("message", Json::Str(d.message)),
                ])
            })
            .collect();
        let notif = Json::obj(vec![
            ("jsonrpc", Json::Str("2.0".into())),
            ("method", Json::Str("textDocument/publishDiagnostics".into())),
            (
                "params",
                Json::obj(vec![
                    ("uri", Json::Str(path_to_uri(&path))),
                    ("diagnostics", Json::Arr(diag_json)),
                ]),
            ),
        ]);
        write_lsp_message(writer, &notif)?;
    }
    Ok(())
}

pub fn run_lsp_stdio() -> i32 {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut reader = BufReader::new(stdin.lock());
    let mut writer = BufWriter::new(stdout.lock());
    let mut state = LspState::default();
    let mut shutdown_requested = false;

    loop {
        let msg = match read_lsp_message(&mut reader) {
            Ok(Some(m)) => m,
            Ok(None) => break,
            Err(_) => break,
        };
        let method = msg.get("method").and_then(|v| v.as_str()).unwrap_or("");
        let id = msg.get("id").cloned();

        match method {
            "initialize" => {
                let result = Json::obj(vec![
                    (
                        "capabilities",
                        Json::obj(vec![
                            ("textDocumentSync", Json::Num(1.0)),
                            ("hoverProvider", Json::Bool(true)),
                            ("definitionProvider", Json::Bool(true)),
                            (
                                "completionProvider",
                                Json::obj(vec![(
                                    "triggerCharacters",
                                    Json::Arr(vec![
                                        Json::Str(".".into()),
                                        Json::Str(":".into()),
                                    ]),
                                )]),
                            ),
                        ]),
                    ),
                    (
                        "serverInfo",
                        Json::obj(vec![
                            ("name", Json::Str("elang-lsp".into())),
                            ("version", Json::Str("0.1.0".into())),
                        ]),
                    ),
                ]);
                if let Some(req_id) = id {
                    let resp = Json::obj(vec![
                        ("jsonrpc", Json::Str("2.0".into())),
                        ("id", req_id),
                        ("result", result),
                    ]);
                    let _ = write_lsp_message(&mut writer, &resp);
                }
            }
            "initialized" => {}
            "shutdown" => {
                shutdown_requested = true;
                if let Some(req_id) = id {
                    let resp = Json::obj(vec![
                        ("jsonrpc", Json::Str("2.0".into())),
                        ("id", req_id),
                        ("result", Json::Null),
                    ]);
                    let _ = write_lsp_message(&mut writer, &resp);
                }
            }
            "exit" => {
                return if shutdown_requested { 0 } else { 1 };
            }
            "textDocument/didOpen" => {
                if let Some(td) = msg.get("params").and_then(|p| p.get("textDocument")) {
                    if let (Some(uri), Some(text)) = (
                        td.get("uri").and_then(|v| v.as_str()),
                        td.get("text").and_then(|v| v.as_str()),
                    ) {
                        let diags = state.update_doc(uri, text.to_string());
                        let _ = publish_diags(&mut writer, diags);
                    }
                }
            }
            "textDocument/didChange" => {
                if let Some(params) = msg.get("params") {
                    let uri = params
                        .get("textDocument")
                        .and_then(|td| td.get("uri"))
                        .and_then(|v| v.as_str());
                    let text = params
                        .get("contentChanges")
                        .and_then(|cc| match cc {
                            Json::Arr(v) => v.last(),
                            _ => None,
                        })
                        .and_then(|c| c.get("text"))
                        .and_then(|v| v.as_str());
                    if let (Some(u), Some(t)) = (uri, text) {
                        let diags = state.update_doc(u, t.to_string());
                        let _ = publish_diags(&mut writer, diags);
                    }
                }
            }
            "textDocument/didSave" => {
                if let Some(td) = msg.get("params").and_then(|p| p.get("textDocument")) {
                    if let Some(uri) = td.get("uri").and_then(|v| v.as_str()) {
                        let path = uri_to_path(uri);
                        if let Ok(disk_src) = fs::read_to_string(&path) {
                            let diags = state.update_doc(uri, disk_src);
                            let _ = publish_diags(&mut writer, diags);
                        }
                    }
                }
            }
            "textDocument/didClose" => {
                if let Some(td) = msg.get("params").and_then(|p| p.get("textDocument")) {
                    if let Some(uri) = td.get("uri").and_then(|v| v.as_str()) {
                        let diags = state.close_doc(uri);
                        let _ = publish_diags(&mut writer, diags);
                    }
                }
            }
            "textDocument/hover" => {
                let res = (|| -> Option<Json> {
                    let params = msg.get("params")?;
                    let uri = params.get("textDocument")?.get("uri")?.as_str()?;
                    let pos = params.get("position")?;
                    let line0 = pos.get("line")?.as_usize()?;
                    let col0 = pos.get("character")?.as_usize()?;
                    let md = state.hover(uri, line0, col0)?;
                    Some(Json::obj(vec![(
                        "contents",
                        Json::obj(vec![
                            ("kind", Json::Str("markdown".into())),
                            ("value", Json::Str(md)),
                        ]),
                    )]))
                })();
                if let Some(req_id) = id {
                    let resp = Json::obj(vec![
                        ("jsonrpc", Json::Str("2.0".into())),
                        ("id", req_id),
                        ("result", res.unwrap_or(Json::Null)),
                    ]);
                    let _ = write_lsp_message(&mut writer, &resp);
                }
            }
            "textDocument/definition" => {
                let res = (|| -> Option<Json> {
                    let params = msg.get("params")?;
                    let uri = params.get("textDocument")?.get("uri")?.as_str()?;
                    let pos = params.get("position")?;
                    let line0 = pos.get("line")?.as_usize()?;
                    let col0 = pos.get("character")?.as_usize()?;
                    let (target_path, sp) = state.definition(uri, line0, col0)?;
                    let l0 = sp.line.saturating_sub(1);
                    let c0 = sp.col.saturating_sub(1);
                    let range = Json::obj(vec![
                        ("start", Json::obj(vec![("line", Json::Num(l0 as f64)), ("character", Json::Num(c0 as f64))])),
                        ("end", Json::obj(vec![("line", Json::Num(l0 as f64)), ("character", Json::Num((c0 + 1) as f64))])),
                    ]);
                    Some(Json::obj(vec![
                        ("uri", Json::Str(path_to_uri(&target_path))),
                        ("range", range),
                    ]))
                })();
                if let Some(req_id) = id {
                    let resp = Json::obj(vec![
                        ("jsonrpc", Json::Str("2.0".into())),
                        ("id", req_id),
                        ("result", res.unwrap_or(Json::Null)),
                    ]);
                    let _ = write_lsp_message(&mut writer, &resp);
                }
            }
            "textDocument/completion" => {
                let res = (|| -> Option<Json> {
                    let params = msg.get("params")?;
                    let uri = params.get("textDocument")?.get("uri")?.as_str()?;
                    let pos = params.get("position")?;
                    let line0 = pos.get("line")?.as_usize()?;
                    let col0 = pos.get("character")?.as_usize()?;
                    let items = state.completion(uri, line0, col0);
                    let json_items = items
                        .into_iter()
                        .map(|it| {
                            Json::obj(vec![
                                ("label", Json::Str(it.label)),
                                ("kind", Json::Num(it.kind as f64)),
                                ("detail", Json::Str(it.detail)),
                            ])
                        })
                        .collect();
                    Some(Json::Arr(json_items))
                })();
                if let Some(req_id) = id {
                    let resp = Json::obj(vec![
                        ("jsonrpc", Json::Str("2.0".into())),
                        ("id", req_id),
                        ("result", res.unwrap_or(Json::Arr(Vec::new()))),
                    ]);
                    let _ = write_lsp_message(&mut writer, &resp);
                }
            }
            _ => {
                if let Some(req_id) = id {
                    let resp = Json::obj(vec![
                        ("jsonrpc", Json::Str("2.0".into())),
                        ("id", req_id),
                        ("result", Json::Null),
                    ]);
                    let _ = write_lsp_message(&mut writer, &resp);
                }
            }
        }
    }
    0
}
