# Contributing to ELang

Thank you for your interest in contributing to ELang!

## Prerequisites

- [Rust toolchain](https://rustup.rs/) (`cargo`, `rustc`)
- `gcc` (C11 compiler)
- `tcc` (optional, used by `--dev` / `--tcc` tests if available)

## Building & Testing

```bash
# Build the compiler
cargo build

# Run the full Rust unit & compiler integration test suite
cargo test

# Run VS Code extension block-pair tests (requires Node.js)
node editors/vscode-elang/test_block_pairs.js
```

## Codebase Map

| Path | Responsibility |
| --- | --- |
| `src/token.rs`, `src/lexer.rs` | Tokens and lexer |
| `src/ast.rs`, `src/parser.rs` | AST definitions and recursive-descent parser |
| `src/types.rs`, `src/checker.rs` | Type checking, ownership/borrow rules, arena & thread checks |
| `src/mono.rs` | Generic monomorphization |
| `src/module.rs`, `src/pkg.rs` | Multi-file `use` resolution and `elang.toml` package manager |
| `src/codegen_c.rs` | C11 code generator and runtime primitives |
| `src/driver.rs`, `src/main.rs` | Build profiles, incremental `.o` cache, and CLI |
| `src/lsp.rs` | Language Server Protocol (`elang lsp`) |
| `tests/compiler_tests.rs` | End-to-end compile-and-run test suite |

## Pull Request Guidelines

1. Keep changes focused and well-tested—add end-to-end tests in `tests/compiler_tests.rs` for any new syntax, type rule, or runtime behavior.
2. Ensure `cargo test` passes before opening a pull request.
3. Update `SPEC.md` if you change or add language syntax or standard library functions.
4. Keep existing behavior safe by default (checked arithmetic/bounds and deterministic memory cleanup).
