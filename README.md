# ELang

**ELang** is a compiled systems programming language designed for C/Rust-level performance, clean `... end` syntax, and deterministic memory safety **without a garbage collector or lifetime annotations**.

It parses, type-checks, and verifies ownership/lifetimes in Rust, then compiles to C11 and native Linux binaries via `gcc` (or `tcc` in dev mode).

---

## Key Features

- **Native performance, zero GC:** Compiles to C11 (`gcc -O2`/`-O3`, or `tcc` for fast dev builds) with deterministic scope-based cleanup (`end`) and optional `--release-unsafe` peak-speed builds.
- **Safe by default:** Runtime checks for integer overflow (`+`, `-`, `*`, unary `-`, signed `INT_MIN / -1`), division/modulo by zero, invalid bit shifts, and out-of-bounds indexing (`list`, `array`, `bytes`, `str`).
- **Mutable Value Semantics (no `'a` lifetimes):** Simple parameter modes—`read` (zero-copy borrow), `mut` (exclusive in-place mutation), and `take` (ownership transfer)—plus compile-time loop-modification guards.
- **First-class `arena` memory:** Fast bump-allocated scratch `bytes` freed in bulk at `end`, with compile-time escape analysis and `.reset()` invalidation.
- **Fearless concurrency:** Safe OS threads (`spawn` / `Thread[T]`), `async fn` / `await`, `Chan[T]`, `Mutex[T]`, and `RwLock[T]` with compile-time data-race prevention.
- **Expressive type system:** Generics, structs, traits (`with`), tagged enums with exhaustive `match`, closures, and `Result[T]` with `?` error propagation.
- **C FFI & raw pointers:** `extern fn` and `ptr[T]` inside `unsafe ... end` blocks.
- **Built-in tooling:** Multi-file `use` modules with incremental `.o` caching, built-in test runner (`elang test`), package manager (`elang.toml`), Language Server (`elang lsp`), and a VS Code extension.

---

## Quick Start

### Prerequisites

- Linux with `gcc` installed (and optionally `tcc` for fast dev compiles)
- [Rust toolchain](https://rustup.rs/) (`cargo`)

### Build & Install

```bash
git clone https://github.com/SanketGangarde/ELang.git
cd ELang

# Build release binary at ./target/release/elang
cargo build --release

# Or install `elang` globally to ~/.cargo/bin
cargo install --path .
```

### Hello World

Create `hello.el`:

```el
let name = ask("Your name: ")
writeln "Hello, ", name, "!"
```

Run it:

```bash
elang run hello.el
```

---

## Language Tour

### Functions, Structs, Traits & `Result`

```el
trait Greeter
    fn greet(self)
end

struct User with Greeter
    str name
    int age

    fn greet(self)
        writeln "Hello, ", self.name, " (", self.age, ")"
    end

    fn birthday(mut self)
        set self.age = self.age + 1
    end
end

fn Result[int] double_file(str path)
    let text = read_file(path)?
    let int n = text.trim()?
    return ok(n * 2)
end

let u = User(name: "Sanket", age: 22)
u.birthday()
u.greet()
```

### Enums & Exhaustive `match`

```el
enum Shape
    Circle(f64 radius)
    Rect(f64 w, f64 h)
    Empty
end

let sh = Shape.Circle(5.0)
match sh
    case Shape.Circle(r)
        writeln r * r
    case Shape.Rect(w, h)
        writeln w * h
    case Shape.Empty
        writeln 0.0
end
```

### Arenas & Scratch Memory

```el
arena scratch(4096)
    let buf = scratch.bytes(64)
    set buf[0] = 65 as u8
    writeln buf[0], " len=", buf.len()
    scratch.reset()
end
```

### Concurrency (`spawn`, `Chan[T]`, `async`/`await`)

```el
fn worker(Chan[int] ch)
    ch.send(10)
    ch.send(20)
    ch.close()
end

let ch = Chan[int]()
let t = spawn worker(ch)

repeat v in ch
    writeln v
end
t.join()
```

### `unsafe` & C FFI

```el
extern fn i32 getpid()

let i32 x = 10
unsafe
    writeln "pid=", getpid()
    let p = ptr_of(x)
    p.write(42)
    writeln p.read()
end
```

---

## CLI Usage

```text
elang init [name]                         Create a new project (elang.toml, src/, tests/)
elang add <name> --path <dir>             Add a local path dependency to elang.toml
elang add <name> --git <url> [--branch b] Add a git dependency to elang.toml
elang install                             Install dependencies from elang.toml
elang check [file.el]                     Check syntax, types, and ownership
elang build [file.el] [-o out] [--dev|--release|--release-unsafe] [--tcc] [--emit-c]
elang run   [file.el] [--dev|--release|--release-unsafe] [--tcc] [-- args...]
elang test  [file.el] [--filter <name>] [--dev|--release] [--tcc]
elang lsp                                 Run the Language Server Protocol over stdio
```

| Profile / Flag | Behavior |
| --- | --- |
| `--dev` | Fast compile (`tcc` if available, else `gcc -O0`) with safety checks |
| *(default)* | Safe profile (`gcc -O2`) with overflow & bounds checks enabled |
| `--release` | `gcc -O3` with runtime safety checks enabled |
| `--release-unsafe` | `gcc -O3` with runtime overflow & bounds checks stripped |
| `--emit-c` | Keep generated `.c` files alongside the output binary |

---

## Editor Support

A VS Code extension with syntax highlighting, block-pair colors, and LSP integration (diagnostics, autocomplete, hover, go-to-definition) is included in [`editors/vscode-elang/`](editors/vscode-elang).

You can install a packaged `.vsix` from GitHub Releases (or package/load [`editors/vscode-elang/`](editors/vscode-elang) directly in VS Code) and point `elang.serverPath` in VS Code settings to your `elang` binary.

---

## Repository Structure

```text
.
├── src/                # Compiler frontend, type/ownership checker, C11 codegen, LSP, pkg manager
├── tests/              # End-to-end compiler & runtime integration tests
├── benchmarks/         # Comparison benchmarks (ELang vs C vs Python)
├── editors/            # VS Code language extension & VSIX package
├── SPEC.md             # Full v0.1 language specification & user guide
└── Cargo.toml          # Rust crate manifest
```

### Running Compiler Tests

```bash
cargo test
```

---

## Documentation & Contributing

- See [`GUIDE.md`](GUIDE.md) for the complete step-by-step ELang programming guide (from variables and loops to generics, concurrency, and C FFI).
- See [`SPEC.md`](SPEC.md) for the concise v0.1 specification and reference.
- See [`CONTRIBUTING.md`](CONTRIBUTING.md) if you'd like to build from source, run the test suite, or open a pull request.

## License

Licensed under the [MIT License](LICENSE).
