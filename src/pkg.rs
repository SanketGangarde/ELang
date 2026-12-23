use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DepSpec {
    Path(String),
    Git {
        url: String,
        branch: Option<String>,
    },
}

#[derive(Debug, Clone)]
pub struct PackageManifest {
    pub name: String,
    pub version: String,
    pub entry: String,
    pub dependencies: BTreeMap<String, DepSpec>,
}

impl Default for PackageManifest {
    fn default() -> Self {
        Self {
            name: "app".into(),
            version: "0.1.0".into(),
            entry: "src/main.el".into(),
            dependencies: BTreeMap::new(),
        }
    }
}

pub fn find_manifest_from(start: &Path) -> Option<PathBuf> {
    let mut cur = if start.is_file() {
        start.parent()?.to_path_buf()
    } else {
        start.to_path_buf()
    };
    loop {
        let candidate = cur.join("elang.toml");
        if candidate.is_file() {
            return Some(candidate);
        }
        if !cur.pop() {
            return None;
        }
    }
}

pub fn parse_manifest_str(src: &str) -> Result<PackageManifest, String> {
    let mut m = PackageManifest::default();
    let mut section = String::new();

    for (line_idx, raw_line) in src.lines().enumerate() {
        let line = strip_toml_comment(raw_line).trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            section = line[1..line.len() - 1].trim().to_string();
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            return Err(format!("elang.toml:{}: expected key = value", line_idx + 1));
        };
        let key = k.trim();
        let val = v.trim();
        match section.as_str() {
            "package" => match key {
                "name" => m.name = unquote(val)?,
                "version" => m.version = unquote(val)?,
                "entry" => m.entry = unquote(val)?,
                _ => {}
            },
            "dependencies" => {
                let dep = parse_dep_value(val, line_idx + 1)?;
                m.dependencies.insert(key.to_string(), dep);
            }
            _ => {}
        }
    }
    Ok(m)
}

fn strip_toml_comment(s: &str) -> &str {
    let mut in_str = false;
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'"' => {
                if i == 0 || bytes[i - 1] != b'\\' {
                    in_str = !in_str;
                }
            }
            b'#' if !in_str => return &s[..i],
            _ => {}
        }
        i += 1;
    }
    s
}

fn unquote(v: &str) -> Result<String, String> {
    let t = v.trim();
    if t.starts_with('"') && t.ends_with('"') && t.len() >= 2 {
        Ok(t[1..t.len() - 1].replace("\\\"", "\"").replace("\\\\", "\\"))
    } else {
        Err(format!("expected quoted string, found '{}'", v))
    }
}

fn parse_dep_value(val: &str, line_no: usize) -> Result<DepSpec, String> {
    let t = val.trim();
    if t.starts_with('"') {
        return Ok(DepSpec::Path(unquote(t)?));
    }
    if !(t.starts_with('{') && t.ends_with('}')) {
        return Err(format!(
            "elang.toml:{}: expected string or {{ path = \"...\" }} / {{ git = \"...\" }}",
            line_no
        ));
    }
    let inner = &t[1..t.len() - 1];
    let mut path_opt = None;
    let mut git_opt = None;
    let mut branch_opt = None;
    for part in split_top_commas(inner) {
        let Some((pk, pv)) = part.split_once('=') else {
            continue;
        };
        match pk.trim() {
            "path" => path_opt = Some(unquote(pv)?),
            "git" => git_opt = Some(unquote(pv)?),
            "branch" | "tag" | "rev" => branch_opt = Some(unquote(pv)?),
            _ => {}
        }
    }
    if let Some(p) = path_opt {
        Ok(DepSpec::Path(p))
    } else if let Some(url) = git_opt {
        Ok(DepSpec::Git {
            url,
            branch: branch_opt,
        })
    } else {
        Err(format!(
            "elang.toml:{}: dependency must specify 'path' or 'git'",
            line_no
        ))
    }
}

fn split_top_commas(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut in_str = false;
    let mut start = 0;
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'"' && (i == 0 || b[i - 1] != b'\\') {
            in_str = !in_str;
        } else if b[i] == b',' && !in_str {
            out.push(&s[start..i]);
            start = i + 1;
        }
        i += 1;
    }
    if start < s.len() {
        out.push(&s[start..]);
    }
    out
}

pub fn load_manifest(path: &Path) -> Result<PackageManifest, String> {
    let src = fs::read_to_string(path)
        .map_err(|e| format!("failed to read '{}': {}", path.display(), e))?;
    parse_manifest_str(&src)
}

pub fn format_manifest(m: &PackageManifest) -> String {
    let mut out = String::new();
    out.push_str("[package]\n");
    out.push_str(&format!("name = \"{}\"\n", m.name));
    out.push_str(&format!("version = \"{}\"\n", m.version));
    out.push_str(&format!("entry = \"{}\"\n\n", m.entry));
    out.push_str("[dependencies]\n");
    for (name, spec) in &m.dependencies {
        match spec {
            DepSpec::Path(p) => out.push_str(&format!("{} = {{ path = \"{}\" }}\n", name, p)),
            DepSpec::Git { url, branch } => {
                if let Some(b) = branch {
                    out.push_str(&format!(
                        "{} = {{ git = \"{}\", branch = \"{}\" }}\n",
                        name, url, b
                    ));
                } else {
                    out.push_str(&format!("{} = {{ git = \"{}\" }}\n", name, url));
                }
            }
        }
    }
    out
}

pub fn save_manifest(path: &Path, m: &PackageManifest) -> Result<(), String> {
    fs::write(path, format_manifest(m))
        .map_err(|e| format!("failed to write '{}': {}", path.display(), e))
}

pub fn resolve_package_entry(pkg_dir: &Path, pkg_name: &str) -> Result<PathBuf, String> {
    let pkg_toml = pkg_dir.join("elang.toml");
    if pkg_toml.is_file() {
        let pm = load_manifest(&pkg_toml)?;
        let candidate = pkg_dir.join(&pm.entry);
        if candidate.is_file() {
            return fs::canonicalize(&candidate).map_err(|e| e.to_string());
        }
    }
    for rel in [
        "src/lib.el",
        "lib.el",
        &format!("{}.el", pkg_name),
        &format!("src/{}.el", pkg_name),
        "src/main.el",
    ] {
        let candidate = pkg_dir.join(rel);
        if candidate.is_file() {
            return fs::canonicalize(&candidate).map_err(|e| e.to_string());
        }
    }
    Err(format!(
        "package '{}' at '{}' has no entry '.el' file (expected src/lib.el, lib.el, {}.el, or elang.toml entry)",
        pkg_name,
        pkg_dir.display(),
        pkg_name
    ))
}

pub fn resolve_dep_entry(
    manifest_dir: &Path,
    pkg_name: &str,
    spec: &DepSpec,
) -> Result<PathBuf, String> {
    match spec {
        DepSpec::Path(rel) => {
            let p = Path::new(rel);
            let target = if p.is_absolute() {
                p.to_path_buf()
            } else {
                manifest_dir.join(p)
            };
            if target.is_file() {
                fs::canonicalize(&target).map_err(|e| e.to_string())
            } else if target.is_dir() {
                resolve_package_entry(&target, pkg_name)
            } else {
                Err(format!(
                    "dependency '{}' path '{}' does not exist",
                    pkg_name,
                    target.display()
                ))
            }
        }
        DepSpec::Git { url, branch } => {
            let pkg_dir = manifest_dir.join(".elang_pkgs").join(pkg_name);
            if !pkg_dir.exists() {
                install_git_dep(&pkg_dir, pkg_name, url, branch.as_deref())?;
            }
            resolve_package_entry(&pkg_dir, pkg_name)
        }
    }
}

fn install_git_dep(
    dest: &Path,
    pkg_name: &str,
    url: &str,
    branch: Option<&str>,
) -> Result<(), String> {
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let mut cmd = Command::new("git");
    cmd.arg("clone").arg("--depth").arg("1");
    if let Some(b) = branch {
        cmd.arg("--branch").arg(b);
    }
    let out = cmd
        .arg(url)
        .arg(dest)
        .output()
        .map_err(|e| format!("failed to execute 'git clone' for '{}': {}", pkg_name, e))?;
    if !out.status.success() {
        return Err(format!(
            "git clone failed for '{}':\n{}",
            pkg_name,
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    Ok(())
}

fn git_head_rev(dir: &Path) -> Option<String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .arg("rev-parse")
        .arg("HEAD")
        .output()
        .ok()?;
    if out.status.success() {
        Some(String::from_utf8_lossy(&out.stdout).trim().to_string())
    } else {
        None
    }
}

pub fn write_lockfile(manifest_dir: &Path, manifest: &PackageManifest) -> Result<(), String> {
    let mut out = String::from("# Auto-generated by elang\n\n");
    for (name, spec) in &manifest.dependencies {
        out.push_str("[[package]]\n");
        out.push_str(&format!("name = \"{}\"\n", name));
        match spec {
            DepSpec::Path(p) => {
                out.push_str("source = \"path\"\n");
                out.push_str(&format!("path = \"{}\"\n\n", p));
            }
            DepSpec::Git { url, branch } => {
                let pkg_dir = manifest_dir.join(".elang_pkgs").join(name);
                let rev = git_head_rev(&pkg_dir).unwrap_or_else(|| "unknown".into());
                out.push_str("source = \"git\"\n");
                out.push_str(&format!("url = \"{}\"\n", url));
                if let Some(b) = branch {
                    out.push_str(&format!("branch = \"{}\"\n", b));
                }
                out.push_str(&format!("rev = \"{}\"\n\n", rev));
            }
        }
    }
    fs::write(manifest_dir.join("elang.lock"), out)
        .map_err(|e| format!("failed to write elang.lock: {}", e))
}

pub fn init_project(dir: &Path, name_opt: Option<&str>) -> Result<(), String> {
    let manifest_path = dir.join("elang.toml");
    if manifest_path.exists() {
        return Err("elang.toml already exists in this directory".into());
    }
    let proj_name = name_opt
        .map(|s| s.to_string())
        .or_else(|| {
            dir.file_name()
                .and_then(|s| s.to_str())
                .map(|s| s.to_string())
        })
        .unwrap_or_else(|| "app".into());

    let m = PackageManifest {
        name: proj_name.clone(),
        version: "0.1.0".into(),
        entry: "src/main.el".into(),
        dependencies: BTreeMap::new(),
    };
    save_manifest(&manifest_path, &m)?;

    fs::create_dir_all(dir.join("src")).map_err(|e| e.to_string())?;
    fs::create_dir_all(dir.join("tests")).map_err(|e| e.to_string())?;

    let main_path = dir.join("src/main.el");
    if !main_path.exists() {
        fs::write(
            &main_path,
            format!(
                "fn int add(int a, int b)\n    return a + b\nend\n\nwriteln \"Hello from {}!\"\n",
                proj_name
            ),
        )
        .map_err(|e| e.to_string())?;
    }
    let test_path = dir.join("tests/basic_test.el");
    if !test_path.exists() {
        fs::write(
            &test_path,
            "fn int double_num(int x)\n    return x * 2\nend\n\ntest \"basic math\"\n    assert double_num(21) == 42\nend\n",
        )
        .map_err(|e| e.to_string())?;
    }
    Ok(())
}

pub fn add_dependency(dir: &Path, name: &str, spec: DepSpec) -> Result<(), String> {
    let manifest_path = dir.join("elang.toml");
    if !manifest_path.exists() {
        return Err("no elang.toml found in current directory; run 'elang init' first".into());
    }
    let mut m = load_manifest(&manifest_path)?;
    // Verify / install dependency immediately
    let _entry = resolve_dep_entry(dir, name, &spec)?;
    m.dependencies.insert(name.to_string(), spec);
    save_manifest(&manifest_path, &m)?;
    write_lockfile(dir, &m)?;
    Ok(())
}

pub fn install_dependencies(dir: &Path) -> Result<usize, String> {
    let manifest_path = dir.join("elang.toml");
    if !manifest_path.exists() {
        return Err("no elang.toml found in current directory".into());
    }
    let m = load_manifest(&manifest_path)?;
    let mut count = 0usize;
    for (name, spec) in &m.dependencies {
        if let DepSpec::Git { url, branch } = spec {
            let pkg_dir = dir.join(".elang_pkgs").join(name);
            if !pkg_dir.exists() {
                install_git_dep(&pkg_dir, name, url, branch.as_deref())?;
                count += 1;
            } else {
                let _ = Command::new("git").arg("-C").arg(&pkg_dir).arg("pull").output();
            }
        }
        let _ = resolve_dep_entry(dir, name, spec)?;
    }
    write_lockfile(dir, &m)?;
    Ok(count)
}

pub fn discover_test_files(root: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    collect_test_files_rec(root, &mut files);
    files.sort();
    files
}

fn collect_test_files_rec(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for ent in entries.flatten() {
        let p = ent.path();
        if let Some(name) = p.file_name().and_then(|s| s.to_str()) {
            if matches!(
                name,
                ".elang_cache" | ".elang_pkgs" | "target" | ".git" | "node_modules"
            ) {
                continue;
            }
        }
        if p.is_dir() {
            collect_test_files_rec(&p, out);
        } else if p.extension().and_then(|e| e.to_str()) == Some("el") {
            if let Ok(src) = fs::read_to_string(&p) {
                if let Ok(toks) = crate::lexer::tokenize(&src) {
                    if let Ok(prog) = crate::parser::Parser::new(toks).parse_program() {
                        if prog
                            .items
                            .iter()
                            .any(|it| matches!(it, crate::ast::TopItem::Test(_)))
                        {
                            out.push(p);
                        }
                    }
                }
            }
        }
    }
}
