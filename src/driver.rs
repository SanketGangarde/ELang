use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::checker::Checker;
use crate::codegen_c::{CodegenC, CodegenOptions};
use crate::lexer::tokenize;
use crate::module::{fnv1a_64, load_project};
use crate::parser::Parser;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BuildProfile {
    Dev,
    #[default]
    Safe,
    Release,
}

#[derive(Debug, Clone, Default)]
pub struct CompileOptions {
    pub release_unsafe: bool,
    pub emit_c: bool,
    pub output: Option<PathBuf>,
    pub profile: BuildProfile,
    pub prefer_tcc: bool,
    pub test_mode: bool,
    pub test_filter: Option<String>,
}

#[derive(Debug, Clone)]
pub struct BuildStats {
    pub output: PathBuf,
    pub compiled_modules: usize,
    pub cached_modules: usize,
}

pub fn compile_source_to_c(src: &str, release_unsafe: bool) -> Result<String, String> {
    let tokens = tokenize(src).map_err(|e| format!("lex error: {}", e))?;
    let mut parser = Parser::new(tokens);
    let program = parser
        .parse_program()
        .map_err(|e| format!("parse error: {}", e))?;
    let checked = Checker::check(&program).map_err(|e| format!("type error: {}", e))?;
    Ok(CodegenC::generate(
        &checked.programs[checked.entry_idx],
        &checked,
        CodegenOptions {
            release_unsafe,
            ..Default::default()
        },
    ))
}

pub fn check_file(input: &Path) -> Result<usize, String> {
    let graph = load_project(input)?;
    let _checked = Checker::check_project(&graph)
        .map_err(|(idx, e)| format!("{}: type error: {}", graph.modules[idx].path.display(), e))?;
    Ok(graph.modules.len())
}

pub fn build_file(input: &Path, opts: &CompileOptions) -> Result<PathBuf, String> {
    build_file_with_stats(input, opts).map(|s| s.output)
}

pub fn build_file_with_stats(input: &Path, opts: &CompileOptions) -> Result<BuildStats, String> {
    let graph = load_project(input)?;
    let checked = Checker::check_project(&graph)
        .map_err(|(idx, e)| format!("{}: type error: {}", graph.modules[idx].path.display(), e))?;

    let stem = input
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("out");
    let out_bin = opts
        .output
        .clone()
        .unwrap_or_else(|| input.with_file_name(stem));

    let cache_dir = out_bin
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
        .join(".elang_cache");
    fs::create_dir_all(&cache_dir)
        .map_err(|e| format!("failed to create cache dir '{}': {}", cache_dir.display(), e))?;

    let programs: Vec<&_> = checked.programs.iter().collect();
    let has_tcc = Command::new("tcc").arg("-v").output().is_ok();
    if opts.prefer_tcc && !has_tcc {
        return Err("tcc compiler requested (--tcc) but 'tcc' was not found on PATH".into());
    }
    let use_tcc = !opts.release_unsafe
        && (opts.prefer_tcc || (opts.profile == BuildProfile::Dev && has_tcc));
    let opt_flag = match (opts.profile, opts.release_unsafe) {
        (_, true) | (BuildProfile::Release, false) => "-O3",
        (BuildProfile::Dev, false) => "-O0",
        (BuildProfile::Safe, false) => "-O2",
    };

    let mut obj_paths = Vec::with_capacity(graph.modules.len());
    let mut to_compile: Vec<(usize, PathBuf, PathBuf)> = Vec::new();
    let mut cached_modules = 0usize;

    for (idx, m) in graph.modules.iter().enumerate() {
        let mut key_buf = format!(
            "elang-0.1|unsafe={}|cc={}|opt={}|prefix={}|entry={}|src={:016x}|",
            opts.release_unsafe,
            if use_tcc { "tcc" } else { "gcc" },
            opt_flag,
            m.c_prefix,
            m.is_entry,
            m.source_hash
        );
        if opts.test_mode && idx == checked.entry_idx {
            key_buf.push_str(&format!("test=1|flt={:?}|", opts.test_filter));
        }
        for dep_idx in 0..=idx {
            let dep_cm = &checked.modules[dep_idx];
            key_buf.push_str(&format!(
                "dep({},{:016x});",
                dep_cm.c_prefix, dep_cm.iface_hash
            ));
        }
        let mod_key = fnv1a_64(key_buf.as_bytes());
        let obj_path = cache_dir.join(format!("{}{:016x}.o", m.c_prefix, mod_key));
        let c_path = if opts.emit_c {
            let mod_stem = m
                .path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("mod");
            out_bin.with_file_name(format!("{}.{}.elang.c", stem, mod_stem))
        } else {
            cache_dir.join(format!("{}{:016x}.c", m.c_prefix, mod_key))
        };

        if obj_path.exists() && !opts.emit_c {
            cached_modules += 1;
        } else {
            let c_code = CodegenC::generate_module(
                &programs,
                &checked,
                idx,
                CodegenOptions {
                    release_unsafe: opts.release_unsafe,
                    test_mode: opts.test_mode,
                    test_filter: opts.test_filter.clone(),
                },
            );
            fs::write(&c_path, &c_code)
                .map_err(|e| format!("failed to write '{}': {}", c_path.display(), e))?;
            to_compile.push((idx, c_path, obj_path.clone()));
        }
        obj_paths.push(obj_path);
    }

    let compiled_modules = to_compile.len();

    // Compile cache misses in parallel across worker threads
    if !to_compile.is_empty() {
        let mut errors: Vec<String> = Vec::new();
        let workers = std::thread::available_parallelism()
            .map(|n| n.get().min(8))
            .unwrap_or(4);
        let chunk_size = (to_compile.len() + workers - 1) / workers;
        let remove_c = !opts.emit_c;

        let thread_results: Vec<Result<(), String>> = std::thread::scope(|s| {
            let mut handles = Vec::new();
            for chunk in to_compile.chunks(chunk_size.max(1)) {
                handles.push(
                    std::thread::Builder::new()
                        .stack_size(8 * 1024 * 1024)
                        .spawn_scoped(s, move || {
                            for (_, c_path, obj_path) in chunk {
                                let out = if use_tcc {
                                    Command::new("tcc")
                                        .arg("-c")
                                        .arg(c_path)
                                        .arg("-o")
                                        .arg(obj_path)
                                        .output()
                                        .map_err(|e| format!("failed to run tcc: {}", e))?
                                } else {
                                    Command::new("gcc")
                                        .arg("-std=c11")
                                        .arg(opt_flag)
                                        .arg("-c")
                                        .arg("-Wall")
                                        .arg("-Wextra")
                                        .arg("-Wno-unused-parameter")
                                        .arg("-Wno-unused-variable")
                                        .arg(c_path)
                                        .arg("-o")
                                        .arg(obj_path)
                                        .output()
                                        .map_err(|e| format!("failed to run gcc: {}", e))?
                                };
                                if remove_c {
                                    let _ = fs::remove_file(c_path);
                                }
                                if !out.status.success() {
                                    let stderr = String::from_utf8_lossy(&out.stderr);
                                    return Err(format!(
                                        "{} failed on '{}':\n{}",
                                        if use_tcc { "tcc" } else { "gcc" },
                                        c_path.display(),
                                        stderr
                                    ));
                                }
                            }
                            Ok(())
                        })
                        .unwrap(),
                );
            }
            handles.into_iter().map(|h| h.join().unwrap()).collect()
        });

        for res in thread_results {
            if let Err(e) = res {
                errors.push(e);
            }
        }
        if !errors.is_empty() {
            return Err(errors.join("\n"));
        }
    }

    // Link all object files into final native executable
    let mut link_cmd = if use_tcc {
        Command::new("tcc")
    } else {
        Command::new("gcc")
    };
    for obj in &obj_paths {
        link_cmd.arg(obj);
    }
    link_cmd.arg("-o").arg(&out_bin).arg("-lm").arg("-lpthread");
    let link_out = link_cmd
        .output()
        .map_err(|e| format!("failed to run linker: {}", e))?;
    if !link_out.status.success() {
        let stderr = String::from_utf8_lossy(&link_out.stderr);
        return Err(format!("link failed:\n{}", stderr));
    }

    Ok(BuildStats {
        output: out_bin,
        compiled_modules,
        cached_modules,
    })
}
