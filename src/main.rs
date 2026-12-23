use std::path::{Path, PathBuf};
use std::process::{self, Command};

use elang::driver::{build_file_with_stats, check_file, BuildProfile, CompileOptions};
use elang::pkg::{
    add_dependency, discover_test_files, find_manifest_from, init_project, install_dependencies,
    load_manifest, DepSpec,
};

fn print_usage() {
    eprintln!("ELang Compiler & Package Manager v0.1");
    eprintln!("Usage:");
    eprintln!("  elang init [name]                         Create a new project (elang.toml, src/, tests/)");
    eprintln!("  elang add <name> --path <dir>             Add a local path dependency to elang.toml");
    eprintln!("  elang add <name> --git <url> [--branch b] Add a git dependency to elang.toml");
    eprintln!("  elang install                             Install dependencies from elang.toml");
    eprintln!("  elang check [file.el]                     Check syntax, types, and ownership");
    eprintln!("  elang build [file.el] [-o out] [--dev|--release|--release-unsafe] [--tcc] [--emit-c]");
    eprintln!("  elang run   [file.el] [--dev|--release|--release-unsafe] [--tcc] [-- args...]");
    eprintln!("  elang test  [file.el] [--filter <name>] [--dev|--release] [--tcc]");
    eprintln!("  elang lsp                                 Run the Language Server Protocol over stdio");
}

fn manifest_entry_path(cwd: &Path) -> Option<PathBuf> {
    let mpath = find_manifest_from(cwd)?;
    let m = load_manifest(&mpath).ok()?;
    let mdir = mpath.parent()?;
    Some(mdir.join(m.entry))
}

fn main() {
    let raw_args: Vec<String> = std::env::args().skip(1).collect();
    if raw_args.is_empty() {
        print_usage();
        process::exit(1);
    }

    let (args, prog_args): (&[String], &[String]) =
        if let Some(pos) = raw_args.iter().position(|a| a == "--") {
            (&raw_args[..pos], &raw_args[pos + 1..])
        } else {
            (&raw_args[..], &[])
        };

    let cmd = args[0].as_str();
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));

    match cmd {
        "lsp" => process::exit(elang::lsp::run_lsp_stdio()),
        "init" => {
            let name = args.get(1).map(|s| s.as_str());
            match init_project(&cwd, name) {
                Ok(()) => println!("Initialized ELang project in {}", cwd.display()),
                Err(e) => {
                    eprintln!("error: {}", e);
                    process::exit(1);
                }
            }
            return;
        }
        "add" => {
            if args.len() < 4 {
                eprintln!("Usage: elang add <name> --path <dir> | --git <url> [--branch <b>]");
                process::exit(1);
            }
            let dep_name = &args[1];
            let mut path_val: Option<String> = None;
            let mut git_val: Option<String> = None;
            let mut branch_val: Option<String> = None;
            let mut idx = 2;
            while idx < args.len() {
                match args[idx].as_str() {
                    "--path" => {
                        idx += 1;
                        path_val = args.get(idx).cloned();
                    }
                    "--git" => {
                        idx += 1;
                        git_val = args.get(idx).cloned();
                    }
                    "--branch" | "--tag" => {
                        idx += 1;
                        branch_val = args.get(idx).cloned();
                    }
                    other => {
                        eprintln!("unknown option: {}", other);
                        process::exit(1);
                    }
                }
                idx += 1;
            }
            let spec = if let Some(p) = path_val {
                DepSpec::Path(p)
            } else if let Some(u) = git_val {
                DepSpec::Git {
                    url: u,
                    branch: branch_val,
                }
            } else {
                eprintln!("expected --path <dir> or --git <url>");
                process::exit(1);
            };
            match add_dependency(&cwd, dep_name, spec) {
                Ok(()) => println!("Added dependency '{}'", dep_name),
                Err(e) => {
                    eprintln!("error: {}", e);
                    process::exit(1);
                }
            }
            return;
        }
        "install" => {
            match install_dependencies(&cwd) {
                Ok(n) => println!("Installed/verified dependencies ({} cloned)", n),
                Err(e) => {
                    eprintln!("error: {}", e);
                    process::exit(1);
                }
            }
            return;
        }
        "test" => {
            let mut target_file: Option<PathBuf> = None;
            let mut test_filter: Option<String> = None;
            let mut profile = BuildProfile::Dev;
            let mut prefer_tcc = false;
            let mut idx = 1;
            while idx < args.len() {
                match args[idx].as_str() {
                    "--filter" => {
                        idx += 1;
                        test_filter = args.get(idx).cloned();
                    }
                    "--dev" => profile = BuildProfile::Dev,
                    "--release" => profile = BuildProfile::Release,
                    "--tcc" => {
                        prefer_tcc = true;
                        profile = BuildProfile::Dev;
                    }
                    a if !a.starts_with('-') && target_file.is_none() => {
                        target_file = Some(PathBuf::from(a));
                    }
                    other => {
                        eprintln!("unknown option: {}", other);
                        process::exit(1);
                    }
                }
                idx += 1;
            }
            let files = if let Some(f) = target_file {
                vec![f]
            } else {
                discover_test_files(&cwd)
            };
            if files.is_empty() {
                println!("No ELang test blocks found.");
                return;
            }
            let mut any_failed = false;
            for f in files {
                println!("Running tests in {}", f.display());
                let temp_out = std::env::temp_dir()
                    .join(format!("elang_test_{}_{}", process::id(), any_failed as u8));
                let opts = CompileOptions {
                    release_unsafe: false,
                    emit_c: false,
                    output: Some(temp_out),
                    profile,
                    prefer_tcc,
                    test_mode: true,
                    test_filter: test_filter.clone(),
                };
                match build_file_with_stats(&f, &opts) {
                    Ok(stats) => {
                        let status = Command::new(&stats.output).status().unwrap_or_else(|e| {
                            eprintln!("failed to run test binary: {}", e);
                            process::exit(1);
                        });
                        let _ = std::fs::remove_file(&stats.output);
                        if !status.success() {
                            any_failed = true;
                        }
                    }
                    Err(e) => {
                        eprintln!("{}", e);
                        any_failed = true;
                    }
                }
            }
            process::exit(if any_failed { 1 } else { 0 });
        }
        _ => {}
    }

    let (input, mut i) = if args.get(1).is_some_and(|a| !a.starts_with('-')) {
        (PathBuf::from(&args[1]), 2)
    } else if let Some(entry) = manifest_entry_path(&cwd) {
        (entry, 1)
    } else {
        print_usage();
        process::exit(1);
    };

    let mut output: Option<PathBuf> = None;
    let mut emit_c = false;
    let mut release_unsafe = false;
    let mut prefer_tcc = false;
    let mut profile = if cmd == "run" {
        BuildProfile::Dev
    } else {
        BuildProfile::Safe
    };

    while i < args.len() {
        match args[i].as_str() {
            "-o" => {
                i += 1;
                if i >= args.len() {
                    eprintln!("missing path after -o");
                    process::exit(1);
                }
                output = Some(PathBuf::from(&args[i]));
            }
            "--emit-c" => emit_c = true,
            "--dev" => profile = BuildProfile::Dev,
            "--release" => profile = BuildProfile::Release,
            "--release-unsafe" => {
                release_unsafe = true;
                profile = BuildProfile::Release;
            }
            "--tcc" => {
                prefer_tcc = true;
                profile = BuildProfile::Dev;
            }
            other => {
                eprintln!("unknown option: {}", other);
                process::exit(1);
            }
        }
        i += 1;
    }

    match cmd {
        "check" => {
            if !prog_args.is_empty() {
                eprintln!("unexpected '--' arguments for 'elang check'");
                process::exit(1);
            }
            match check_file(&input) {
                Ok(n) => println!("OK: {} ({} module(s))", input.display(), n),
                Err(e) => {
                    eprintln!("{}", e);
                    process::exit(1);
                }
            }
        }
        "build" => {
            if !prog_args.is_empty() {
                eprintln!("unexpected '--' arguments for 'elang build'");
                process::exit(1);
            }
            let opts = CompileOptions {
                release_unsafe,
                emit_c,
                output,
                profile,
                prefer_tcc,
                test_mode: false,
                test_filter: None,
            };
            match build_file_with_stats(&input, &opts) {
                Ok(stats) => println!(
                    "Built {} (compiled {}, cached {})",
                    stats.output.display(),
                    stats.compiled_modules,
                    stats.cached_modules
                ),
                Err(e) => {
                    eprintln!("{}", e);
                    process::exit(1);
                }
            }
        }
        "run" => {
            let temp_out = std::env::temp_dir().join(format!("elang_run_{}", process::id()));
            let opts = CompileOptions {
                release_unsafe,
                emit_c,
                output: Some(temp_out.clone()),
                profile,
                prefer_tcc,
                test_mode: false,
                test_filter: None,
            };
            let stats = match build_file_with_stats(&input, &opts) {
                Ok(s) => s,
                Err(e) => {
                    eprintln!("{}", e);
                    process::exit(1);
                }
            };
            let status = Command::new(&stats.output)
                .args(prog_args)
                .status()
                .unwrap_or_else(|e| {
                    eprintln!("failed to execute '{}': {}", stats.output.display(), e);
                    process::exit(1);
                });
            let _ = std::fs::remove_file(&stats.output);
            process::exit(status.code().unwrap_or(1));
        }
        _ => {
            print_usage();
            process::exit(1);
        }
    }
}
