use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use crate::ast::{Program, TopItem};
use crate::lexer::tokenize;
use crate::parser::Parser;

#[derive(Debug, Clone)]
pub struct LoadedModule {
    pub idx: usize,
    pub path: PathBuf,
    pub c_prefix: String,
    pub source_hash: u64,
    pub program: Program,
    /// Map from import alias (e.g. "math") to target module index.
    pub imports: HashMap<String, usize>,
    pub is_entry: bool,
}

#[derive(Debug, Clone)]
pub struct ProjectGraph {
    /// Modules in topological order (dependencies come before dependents; entry is last).
    pub modules: Vec<LoadedModule>,
    pub entry_idx: usize,
}

pub fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

#[derive(Debug, Clone)]
pub struct ProjectLoadError {
    pub path: PathBuf,
    pub line: usize,
    pub col: usize,
    pub message: String,
}

pub fn load_project(entry: &Path) -> Result<ProjectGraph, String> {
    load_project_with_overrides(entry, &HashMap::new()).map_err(|e| {
        if e.line > 0 {
            format!("{}:{}:{}: {}", e.path.display(), e.line, e.col, e.message)
        } else {
            e.message
        }
    })
}

pub fn load_project_with_overrides(
    entry: &Path,
    overrides: &HashMap<PathBuf, String>,
) -> Result<ProjectGraph, ProjectLoadError> {
    let canon_entry = fs::canonicalize(entry).unwrap_or_else(|_| entry.to_path_buf());
    if !overrides.contains_key(&canon_entry) && fs::metadata(&canon_entry).is_err() {
        return Err(ProjectLoadError {
            path: entry.to_path_buf(),
            line: 0,
            col: 0,
            message: format!("failed to open '{}'", entry.display()),
        });
    }

    let mut path_to_idx: HashMap<PathBuf, usize> = HashMap::new();
    let mut visiting: Vec<PathBuf> = Vec::new();
    let mut ordered: Vec<LoadedModule> = Vec::new();

    load_recursive(
        &canon_entry,
        true,
        overrides,
        &mut path_to_idx,
        &mut visiting,
        &mut ordered,
    )?;

    // Remap idx fields to match ordered positions, and mark entry_idx
    let mut old_to_new: HashMap<usize, usize> = HashMap::new();
    for (pos, m) in ordered.iter().enumerate() {
        old_to_new.insert(m.idx, pos);
    }
    for m in &mut ordered {
        m.idx = old_to_new[&m.idx];
        for v in m.imports.values_mut() {
            *v = old_to_new[v];
        }
    }
    let entry_idx = ordered.len() - 1;
    Ok(ProjectGraph {
        modules: ordered,
        entry_idx,
    })
}

fn load_recursive(
    canon_path: &Path,
    is_entry: bool,
    overrides: &HashMap<PathBuf, String>,
    path_to_idx: &mut HashMap<PathBuf, usize>,
    visiting: &mut Vec<PathBuf>,
    ordered: &mut Vec<LoadedModule>,
) -> Result<usize, ProjectLoadError> {
    if let Some(&existing) = path_to_idx.get(canon_path) {
        return Ok(existing);
    }
    if let Some(pos) = visiting.iter().position(|p| p == canon_path) {
        let cycle: Vec<String> = visiting[pos..]
            .iter()
            .chain(std::iter::once(&canon_path.to_path_buf()))
            .map(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("?")
                    .to_string()
            })
            .collect();
        return Err(ProjectLoadError {
            path: canon_path.to_path_buf(),
            line: 1,
            col: 1,
            message: format!("circular import detected: {}", cycle.join(" -> ")),
        });
    }

    visiting.push(canon_path.to_path_buf());

    let src = if let Some(text) = overrides.get(canon_path) {
        text.clone()
    } else {
        fs::read_to_string(canon_path).map_err(|e| ProjectLoadError {
            path: canon_path.to_path_buf(),
            line: 0,
            col: 0,
            message: format!("failed to read '{}': {}", canon_path.display(), e),
        })?
    };
    let source_hash = fnv1a_64(src.as_bytes());
    let tokens = tokenize(&src).map_err(|e| ProjectLoadError {
        path: canon_path.to_path_buf(),
        line: e.span.line,
        col: e.span.col,
        message: format!("lex error: {}", e.message),
    })?;
    let mut parser = Parser::new(tokens);
    let program = parser.parse_program().map_err(|e| ProjectLoadError {
        path: canon_path.to_path_buf(),
        line: e.span.line,
        col: e.span.col,
        message: format!("parse error: {}", e.message),
    })?;

    let parent = canon_path.parent().unwrap_or_else(|| Path::new("."));
    let mut imports: HashMap<String, usize> = HashMap::new();

    for item in &program.items {
        if let TopItem::Use(u) = item {
            if imports.contains_key(&u.alias) {
                return Err(ProjectLoadError {
                    path: canon_path.to_path_buf(),
                    line: u.span.line,
                    col: u.span.col,
                    message: format!("duplicate import alias '{}'", u.alias),
                });
            }
            let dep_raw = parent.join(&u.path);
            let mut dep_canon = fs::canonicalize(&dep_raw).unwrap_or_else(|_| dep_raw.clone());
            if !overrides.contains_key(&dep_canon) && fs::metadata(&dep_canon).is_err() {
                // Check elang.toml dependencies from current file's package manifest
                let mut resolved_pkg: Option<PathBuf> = None;
                if let Some(mpath) = crate::pkg::find_manifest_from(canon_path) {
                    if let Ok(manifest) = crate::pkg::load_manifest(&mpath) {
                        if let Some(spec) = manifest.dependencies.get(&u.path) {
                            let mdir = mpath.parent().unwrap_or_else(|| Path::new("."));
                            if let Ok(entry_p) = crate::pkg::resolve_dep_entry(mdir, &u.path, spec) {
                                resolved_pkg = Some(entry_p);
                            }
                        }
                    }
                }
                if let Some(rp) = resolved_pkg {
                    dep_canon = rp;
                } else {
                    return Err(ProjectLoadError {
                        path: canon_path.to_path_buf(),
                        line: u.span.line,
                        col: u.span.col,
                        message: format!("cannot find imported file or package '{}'", u.path),
                    });
                }
            }
            let dep_idx = load_recursive(&dep_canon, false, overrides, path_to_idx, visiting, ordered)?;
            imports.insert(u.alias.clone(), dep_idx);
        }
    }

    visiting.pop();

    let id = ordered.len();
    let path_hash = fnv1a_64(canon_path.to_string_lossy().as_bytes());
    let c_prefix = format!("el_m_{:08x}_", (path_hash & 0xffff_ffff) as u32);

    path_to_idx.insert(canon_path.to_path_buf(), id);
    ordered.push(LoadedModule {
        idx: id,
        path: canon_path.to_path_buf(),
        c_prefix,
        source_hash,
        program,
        imports,
        is_entry,
    });

    Ok(id)
}
