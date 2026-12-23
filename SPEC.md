# ELang v0.1 Specification & User Guide

ELang is a compiled systems programming language designed for C/Rust-level performance, simple `... end` syntax, and deterministic memory safety without a garbage collector.

- **How it compiles:** ELang parses, type-checks, and verifies ownership/lifetimes, then emits C11 compiled to a native Linux binary (`gcc` by default, or `tcc` in dev mode).
- **Safe by default:** Integer overflow (`+`, `-`, `*`, unary `-`, signed `INT_MIN / -1`), division/modulo by zero, invalid bit shifts, and out-of-bounds indexing (`list`, `array`, `bytes`, `str`, `slice`) stop immediately with file/line diagnostics.
- **No GC:** Heap-owned values (`str`, `list`, `map`, `Result`, `Thread`, and structs/enums containing them) are freed deterministically when their scope hits `end`, and `arena` blocks support instant bulk scratch allocation.

---

## 1. How to Install & Use ELang

### Build or Install the Compiler

From the repository root (`/home/dream-girl/Desktop/Dot_NET/ELang`):

```bash
# Build the release compiler at ./target/release/elang
cargo build --release

# Or install `elang` globally into ~/.cargo/bin
cargo install --path .
```

### CLI Commands

```bash
elang check <file.el>
elang build <file.el> [-o out] [--dev|--release|--release-unsafe] [--tcc] [--emit-c]
elang run <file.el>   [--dev|--release|--release-unsafe] [--tcc] [-- args...]
```

| Command / Flag | What It Does |
| --- | --- |
| `elang check app.el` | Checks syntax, types, ownership, and thread/loop safety without compiling C. |
| `elang run app.el` | Compiles in **dev** mode (`tcc` if installed, else `gcc -O0`) and runs immediately. |
| `elang run app.el -- a b` | Forwards arguments after `--` to `args()` inside the program. |
| `elang build app.el` | Compiles with **Safe** profile (`gcc -O2`, overflow + bounds checks enabled). |
| `elang build app.el -o bin` | Writes the output binary to `bin`. |
| `elang build app.el --release` | Compiles with `gcc -O3` and runtime safety checks still enabled. |
| `elang build app.el --release-unsafe` | Compiles with `gcc -O3` and strips runtime overflow/bounds checks for peak speed. |
| `elang build app.el --tcc` | Uses TinyCC (`tcc`) for fast compilation while keeping runtime safety checks. |
| `elang build app.el --emit-c` | Keeps generated `.c` files alongside the build output for inspection. |

### Entry Point Rule

An ELang entry file uses **either** top-level statements **or** `fn main()` (never both in the same file). Comments start with `//`.

```el
// hello.el
let name = ask("Your name: ")
writeln "Hello, ", name, "!"
```

Run it:

```bash
elang run hello.el
```

---

## 2. Variables, Input & Output

- `let name = expr` infers the type automatically; `let Type name = expr` annotates it explicitly.
- `set target = expr` updates a mutable variable, field, or indexed element.
- `write ...` prints without a trailing newline; `writeln ...` prints followed by a newline (comma-separated values print sequentially without spaces).
- `ask()` / `ask(prompt)` reads a line from stdin (`str`, numeric types directly via annotation, or `Result[T]` for safe parsing):

```el
let count = 10
let i32 small = 42
set count = count + 1

write "count = "
writeln count

let text = ask("Line: ")
let int n = ask("Integer: ")
let Result[int] maybe = ask("Safe int: ")
if not maybe.is_ok()
    writeln "Invalid input: ", maybe.error()
end
```

---

## 3. Types & Operators

### Primitive & Built-in Types

| Type | Meaning |
| --- | --- |
| `int` | 64-bit signed integer (`int64_t`) |
| `i8`, `i16`, `i32` | Signed 8 / 16 / 32-bit integers |
| `u8`, `u16`, `u32`, `u64` | Unsigned 8 / 16 / 32 / 64-bit integers |
| `f32`, `f64` | 32 / 64-bit IEEE floats |
| `bool` | `true` or `false` |
| `str` | Length-tracked UTF-8 string |
| `bytes` | Arena-allocated mutable byte slice |
| `list[T]` | Growable heap-backed dynamic array |
| `array[T, N]` | Fixed-size stack array of `N` elements |
| `map[K, V]` | Insertion-ordered hash map (`str`, integer, or `bool` keys) |
| `Result[T]` | `ok(value)` or `err(message)` |
| `Thread[T]` | Handle returned by `spawn`, resolved via `.join()` |
| `ptr[T]` | Raw pointer (`null_ptr()`, `ptr_of()`, ops require `unsafe`) |

### Operators & Conversions

- **Arithmetic:** `+`, `-`, `*`, `/`, `%`, unary `-`
- **Bitwise (all integer types):** `&`, `|`, `^`, `~`, `<<`, `>>`
- **Comparison:** `==`, `!=`, `<`, `<=`, `>`, `>=`
- **Logical:** `and`, `or`, `not`
- **Casting:** `expr as TargetType` (numeric casts and integer <-> `ptr[T]`)
- **Inclusive Range:** `start..end` (used in `repeat i in start..end`)

---

## 4. Control Flow & Loops

```el
if x > 10
    writeln "big"
else
    writeln "small"
end

// Condition loop
repeat x < 5
    set x = x + 1
end

// Inclusive range loop (1, 2, 4, 5)
repeat i in 1..10
    if i == 3
        continue
    end
    if i == 6
        break
    end
    writeln i
end

// List / array loop
repeat item in items
    writeln item
end

// Direct zero-allocation map loops (insertion order preserved)
repeat k in scores
    writeln k
end

repeat k, v in scores
    writeln k, " => ", v
end
```

### Loop Modification Guard

Looping directly over a `map` (`repeat k in m`, `repeat k, v in m`) or `list` (`repeat x in xs`) borrows the collection. Modifying or moving that collection inside the loop body is rejected at compile time with a clear error. If you need to mutate a map while scanning its keys, loop over a key snapshot with `repeat k in m.keys()` instead.

---

## 5. Functions & Ownership (Mutable Value Semantics)

Functions use `fn`, optional return type, function name, typed parameters, and `end`:

```el
fn int add(int a, int b)
    return a + b
end

fn push_double(mut list[int] xs, int val)
    xs.push(val * 2)
end

fn consume(take str s)
    writeln s
end
```

| Parameter Mode | Behavior |
| --- | --- |
| `read` (default) | Zero-copy read-only borrow. Cannot be mutated or moved. |
| `mut` | Exclusive mutable borrow. Mutations apply directly to the caller's variable. |
| `take` | Transfers ownership into the function. Caller cannot use the variable afterward. |

Owned values (`str`, `list[T]`, `map[K, V]`, `Result[T]`, `Thread[T]`, and structs/enums holding them) follow single-owner move semantics: assigning `let b = a` or passing to `take` moves ownership and invalidates `a`. You cannot move an owned element out of a struct field, `list`, `array`, or `map` index; borrow it with `read` or copy explicitly (e.g. `s + ""`).

---

## 6. Structs, Methods, Traits & Enums

### Structs & Traits

Structs group fields and methods (`self`, `mut self`, `take self`) and implement shared behavior via `trait ... end` + `with`:

```el
trait Greeter
    fn greet(self)
end

struct User with Greeter
    str name
    int age

    fn greet(self)
        writeln "hello, ", self.name
    end

    fn birthday(mut self)
        set self.age = self.age + 1
    end
end

fn welcome(Greeter g)
    g.greet()
end

let u = User(name: "sanket", age: 22)
u.birthday()
welcome(u)
```

### Enums & Exhaustive `match`

Enums support simple variants and typed payload variants, `==` / `!=`, printing, and compile-time exhaustive `match` (or fallback `else`):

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

---

## 7. Maps (`map[K, V]`)

Maps keep exact insertion order (including across updates, deletes + reinserts moving to the end, and internal compaction). Unquoted bare keys like `scores[sam]` work in map literals and `.contains`/`.get`/`.remove`/indexing whenever that identifier is not a variable in scope:

```el
let map[str, int] empty = {}
let scores = {sam: 10, alex: 20}
set scores[sam] = 15
set scores["maya"] = 30
writeln scores                  // {sam : 15, alex : 20, maya : 30}

if scores.contains(alex)
    writeln scores.get(alex).unwrap()
end

scores.remove(alex)             // returns bool

repeat k, v in scores
    writeln k, ": ", v
end
```

Methods: `.len()`, `.contains(k)`, `.get(k)` -> `Result[V]`, `.remove(k)` -> `bool`, `.keys()` -> `list[K]`, `.values()` -> `list[V]`.

---

## 8. Arenas, Concurrency & Unsafe FFI

### Arena Memory (`arena` & `bytes`)

`arena` provides fast bump-allocated scratch `bytes` freed all at once at `end`. Escape analysis stops arena `bytes` from leaving their `arena` block, and `.reset()` wipes used bytes and invalidates prior bindings at compile time:

```el
arena scratch(4096)
    let buf = scratch.bytes(64)
    set buf[0] = 65 as u8
    writeln buf[0], " len=", buf.len()
    scratch.reset()
end
```

### Safe Threads (`spawn` & `Thread[T]`)

`spawn` runs a function on a new OS thread and returns `Thread[T]` (`t.join()` returns `T` and consumes `t`):

- `mut` parameters and `ptr[T]` are disallowed in `spawn`.
- Mutable heap containers (`map`, `list`, `bytes`, `arena`, and structs/enums holding them) cannot be shared by `read` across threads; pass them with `take` so ownership transfers exclusively to one thread.
- Owned arguments passed into `spawn` move out of the caller, preventing data races and double-frees.

```el
fn int add_range(int lo, int hi)
    let sum = 0
    repeat i in lo..hi
        set sum = sum + i
    end
    return sum
end

let t1 = spawn add_range(1, 50)
let t2 = spawn add_range(51, 100)
writeln t1.join() + t2.join()   // 5050
```

### `unsafe`, Raw Pointers & C FFI

Raw C calls (`extern fn`) and `ptr[T]` operations require `unsafe ... end`:

```el
extern fn i32 getpid()

let i32 x = 10
let ptr[i32] p = null_ptr()
writeln p.is_null()              // true

unsafe
    writeln "pid=", getpid()
    set p = ptr_of(x)
    p.write(42)
    writeln p.read()             // 42

    let array[u16, 3] buf = [100, 200, 300]
    let bp = ptr_of(buf[0])
    writeln bp.offset(2).read()  // 300
end
```

---

## 9. Multi-File Modules (`use`)

Import another `.el` file with `use "path.el"`. Its namespace defaults to the filename stem (`math.el` -> `math`), and `elang build` caches per-module `.o` object files so only modified modules recompile:

```el
// math.el
fn int add(int a, int b)
    return a + b
end

// main.el
use "math.el"
writeln math.add(3, 4)
```

---

## 10. Standard Library Quick Reference

- **Strings (`str`):** `+` concatenation (flattened single-allocation chains), `.len()`, `.trim()`, `.split(sep)`, `.contains(sub)`, `.starts_with(pre)`, `.ends_with(suf)`, `.slice(start, end)`, `.to_int()` -> `Result[int]`
- **Integers:** `.to_str()` -> `str`
- **Lists (`list[T]`):** `.len()`, `.push(val)`, `.pop()`, `xs[i]` / `set xs[i] = val`
- **Arrays (`array[T, N]`):** `.len()`, `arr[i]` / `set arr[i] = val`
- **Result (`Result[T]`):** `ok(v)`, `err(msg)`, `.is_ok()`, `.unwrap()`, `.error()`
- **Math:** `abs(x)`, `min(a, b)`, `max(a, b)`, `sqrt(x)`, `pow(base, exp)`, `floor(x)`, `ceil(x)`, `round(x)`
- **OS, CLI & Files:** `args()` -> `list[str]`, `env(name)` -> `Result[str]`, `exit(code)`, `read_file(path)` -> `Result[str]`, `write_file(path, text)` -> `Result[bool]`, `sleep_ms(ms)`
- **TCP Sockets:** `tcp_listen(host, port)`, `tcp_local_port(fd)`, `tcp_accept(fd)`, `tcp_connect(host, port)`, `tcp_send(fd, data)`, `tcp_recv(fd, max_bytes)`, `tcp_close(fd)`

---

## 11. Keywords Reserved by Lexer

`let`, `set`, `write`, `writeln`, `if`, `else`, `repeat`, `in`, `break`, `continue`, `fn`, `return`, `struct`, `enum`, `trait`, `with`, `spawn`, `match`, `case`, `arena`, `unsafe`, `extern`, `use`, `end`, `true`, `false`, `mut`, `take`, `read`, `and`, `or`, `not`, `as`, `ok`, `err`

---

## 12. Planned Next

- Optional direct LLVM / native machine-code backend
