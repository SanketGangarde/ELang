# The Complete ELang Programming Guide

Welcome to **ELang**! This guide teaches you how to write ELang programs from scratch—starting from variables and loops all the way to structs, generics, error handling, arenas, concurrency, and C FFI.

For the concise language reference, see [`SPEC.md`](SPEC.md).

---

## Table of Contents

1. [Getting Started & Program Structure](#1-getting-started--program-structure)
2. [Comments, Output & Input](#2-comments-output--input)
3. [Variables & Primitive Types](#3-variables--primitive-types)
4. [Operators & Type Casting](#4-operators--type-casting)
5. [Conditions (`if` / `else`)](#5-conditions-if--else)
6. [Loops (`repeat`, `break`, `continue`)](#6-loops-repeat-break-continue)
7. [Strings (`str`)](#7-strings-str)
8. [Lists (`list[T]`) & Fixed Arrays (`array[T, N]`)](#8-lists-listt--fixed-arrays-arrayt-n)
9. [Maps (`map[K, V]`)](#9-maps-mapk-v)
10. [Functions & Ownership (`read`, `mut`, `take`)](#10-functions--ownership-read-mut-take)
11. [Closures & Function Values (`fn`, `Fn`)](#11-closures--function-values-fn-fn)
12. [Structs, Methods & Traits](#12-structs-methods--traits)
13. [Enums & Pattern Matching (`match`)](#13-enums--pattern-matching-match)
14. [Generics (`[T]`)](#14-generics-t)
15. [Error Handling (`Result[T]` & `?`)](#15-error-handling-resultt--)
16. [Arena Scratch Memory (`arena` & `bytes`)](#16-arena-scratch-memory-arena--bytes)
17. [Concurrency (`spawn`, `Chan`, `Mutex`, `RwLock`, `async`/`await`)](#17-concurrency-spawn-chan-mutex-rwlock-asyncawait)
18. [Low-Level Pointers & C FFI (`unsafe`, `ptr[T]`, `extern fn`)](#18-low-level-pointers--c-ffi-unsafe-ptrt-extern-fn)
19. [Modules, Projects, Testing & CLI](#19-modules-projects-testing--cli)
20. [Standard Library Quick Reference](#20-standard-library-quick-reference)

---

## 1. Getting Started & Program Structure

ELang files end with `.el`.

### Running a File

```bash
elang run hello.el          # Compile quickly (dev mode) and run
elang check hello.el        # Type-check and ownership-check only
elang build hello.el        # Build a native binary (safe mode, gcc -O2)
elang build hello.el -o app # Specify output binary name
```

### Entry Point Rule

An entry `.el` file uses **either** top-level statements **or** `fn main()`, never both in the same file.

**Script style (great for learning and small tools):**

```el
writeln "Hello, ELang!"
```

**`fn main()` style (great when organizing larger files):**

```el
fn main()
    writeln "Hello from main!"
end
```

Notice two things right away:
- **No semicolons `;`** — statements end at the newline.
- **Blocks end with `end`** — no `{ ... }` braces for `if`, `repeat`, `fn`, `struct`, `enum`, `match`, `arena`, or `unsafe`.

---

## 2. Comments, Output & Input

### Comments

Single-line comments start with `//`:

```el
// This is a comment
let x = 10  // Inline comment
```

### Printing Output (`write` and `writeln`)

- `writeln` prints values and adds a newline at the end.
- `write` prints values **without** a newline.
- Comma-separated values print sequentially without automatic spaces (add `" "` when you want spaces):

```el
let age = 22
write "Age: "
writeln age                     // Age: 22
writeln "a=", 1, " b=", 2       // a=1 b=2
```

### Reading User Input (`ask`)

`ask()` or `ask(prompt)` reads a line from standard input (`stdin`). You can read a `str`, parse directly into a number via type annotation, or parse safely with `Result[T]`:

```el
let name = ask("Your name: ")
writeln "Hello, ", name

let int count = ask("Enter an integer: ")
let f64 price = ask("Enter a price: ")

// Safe parsing without crashing on invalid input
let Result[int] maybe_num = ask("Safe integer: ")
if maybe_num.is_ok()
    writeln "You entered: ", maybe_num.unwrap()
else
    writeln "Invalid input: ", maybe_num.error()
end
```

---

## 3. Variables & Primitive Types

### Declaring & Updating Variables

- Use `let name = value` to let ELang infer the type automatically.
- Use `let Type name = value` to write the type explicitly.
- Use `set name = new_value` to update an existing variable, field, or element.

```el
let score = 10              // inferred as int (64-bit signed)
let int explicit_num = 25   // explicit int
let f64 pi = 3.14159        // 64-bit float
let bool active = true      // boolean
let str city = "Pune"       // UTF-8 string

set score = score + 5
writeln score               // 15
```

### All Primitive Types

| Type | Description | Example |
| --- | --- | --- |
| `int` | 64-bit signed integer (`int64_t`) | `let x = 42` |
| `i8`, `i16`, `i32` | Signed 8 / 16 / 32-bit integers | `let i32 n = -10` |
| `u8`, `u16`, `u32`, `u64` | Unsigned 8 / 16 / 32 / 64-bit integers | `let u8 b = 255` |
| `f32`, `f64` | 32-bit and 64-bit IEEE floats | `let f32 r = 1.5` |
| `bool` | Boolean (`true` or `false`) | `let ok = false` |
| `str` | Length-tracked owned UTF-8 string | `let s = "hello"` |

> **Safe by default:** Integer overflow (`+`, `-`, `*`, unary `-`, signed `INT_MIN / -1`), division/modulo by zero, and invalid bit shifts stop immediately at runtime with a file/line error (unless compiled with `--release-unsafe`).

---

## 4. Operators & Type Casting

### Arithmetic, Comparison & Logical

- **Arithmetic:** `+`, `-`, `*`, `/`, `%`, unary `-`
- **Bitwise (integers):** `&`, `|`, `^`, `~`, `<<`, `>>`
- **Comparison:** `==`, `!=`, `<`, `<=`, `>`, `>=`
- **Logical:** `and`, `or`, `not`

```el
let a = 10
let b = 3

writeln a + b, " ", a / b, " ", a % b   // 13 3 1

if a > 5 and not (b == 0)
    writeln "valid"
end
```

### Type Casting (`as`)

ELang does not silently mix different numeric types—convert explicitly with `as`:

```el
let int i = 65
let u8 byte = i as u8
let f64 ratio = (i as f64) / 2.0
writeln byte, " ", ratio               // 65 32.5
```

---

## 5. Conditions (`if` / `else`)

```el
let score = 78

if score >= 90
    writeln "Grade A"
else
    if score >= 75
        writeln "Grade B"
    else
        writeln "Keep going"
    end
end
```

*(Note: `else` starts its own block on the next line; nest `if` inside `else`, or use [`match`](#13-enums--pattern-matching-match) for multiple cases.)*

---

## 6. Loops (`repeat`, `break`, `continue`)

ELang uses `repeat` for all loops.

### Condition Loop (`while`-style)

```el
let x = 1
repeat x <= 5
    writeln x
    set x = x + 1
end
```

### Inclusive Range Loop (`start..end`)

`start..end` includes **both** `start` and `end`:

```el
repeat i in 1..10
    if i == 3
        continue        // skip 3
    end
    if i == 6
        break           // stop at 6
    end
    writeln i           // prints 1, 2, 4, 5
end
```

---

## 7. Strings (`str`)

Strings are owned, length-tracked UTF-8 values.

```el
let first = "Hello"
let full = first + ", " + "ELang!"
writeln full                    // Hello, ELang!
writeln full.len()              // 13

let raw = "  42  "
let trimmed = raw.trim()        // "42"
writeln trimmed.contains("4")   // true
writeln full.starts_with("Hello")
writeln full.ends_with("!")
writeln full.slice(0, 5)        // "Hello"

let parts = "a,b,c".split(",")
writeln parts.len()             // 3

// Number <-> String conversions
let n = 123
writeln n.to_str()              // "123"

let parsed = trimmed.to_int()   // Result[int]
if parsed.is_ok()
    writeln parsed.unwrap() + 8 // 50
end
```

---

## 8. Lists (`list[T]`) & Fixed Arrays (`array[T, N]`)

### Dynamic Lists (`list[T]`)

`list[T]` is a growable heap-allocated array that frees itself automatically when its scope ends.

```el
let nums = [10, 20, 30]         // inferred as list[int]
let list[str] names = []        // empty list requires explicit type

nums.push(40)
set nums[1] = 99
writeln nums[0], " ", nums[1], " len=", nums.len()

let last = nums.pop()
writeln "popped=", last

repeat item in nums
    writeln item
end
```

### Fixed-Size Stack Arrays (`array[T, N]`)

`array[T, N]` lives on the stack with compile-time fixed length `N` and runtime bounds checks:

```el
let array[int, 3] coords = [10, 20, 30]
set coords[2] = 99
writeln coords[2], " len=", coords.len()
```

---

## 9. Maps (`map[K, V]`)

`map[K, V]` is an insertion-ordered hash map (`str`, integer, or `bool` keys).

Unquoted bare keys (like `scores[sam]`) work in map literals and `.contains`/`.get`/`.remove`/indexing whenever that identifier is not already a variable in scope:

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

// Loop keys, or keys and values
repeat k in scores
    writeln k
end

repeat k, v in scores
    writeln k, " => ", v
end
```

**Loop Modification Guard:** Looping directly over a `list` or `map` (`repeat x in xs` or `repeat k, v in m`) borrows it. Mutating or moving that collection inside the loop is rejected at compile time. To modify a map while scanning it, loop over a snapshot of keys:

```el
let scores = {sam: 10, alex: 20}
repeat k in scores.keys()
    set scores[k] = scores[k] + 1
end
```

---

## 10. Functions & Ownership (`read`, `mut`, `take`)

Functions are declared with `fn`, an optional return type, parameters, and `end`:

```el
fn int add(int a, int b)
    return a + b
end

fn greet(str name)
    writeln "Hi, ", name
end

writeln add(3, 4)
greet("Sanket")
```

### Ownership & Parameter Modes (Mutable Value Semantics)

ELang has **no garbage collector** and **no `'a` lifetime annotations**. Owned values (`str`, `list[T]`, `map[K, V]`, `Result[T]`, `Thread[T]`, closures, and structs/enums holding them) have a single owner and are freed deterministically at `end`.

Every function parameter uses one of three modes:

| Mode | Meaning | Caller variable after call |
| --- | --- | --- |
| `read` *(default)* | Zero-copy read-only borrow | Still valid |
| `mut` | Exclusive mutable borrow (changes affect caller) | Still valid (modified) |
| `take` | Transfers ownership into the function | Moved (invalidated) |

```el
fn print_len(str s)                 // read is the default
    writeln s.len()
end

fn push_double(mut list[int] xs, int val)
    xs.push(val * 2)
end

fn consume(take str s)
    writeln "consumed: ", s
end

let items = [1, 2]
push_double(items, 5)               // items is now [1, 2, 10]
writeln items.len()                 // 3

let msg = "hello" + "!"
print_len(msg)                      // msg still valid
consume(msg)                        // ownership moves into consume()
// writeln msg                      // COMPILE ERROR: use of moved variable
```

Assigning an owned variable (`let b = a`) also moves ownership from `a` to `b`. To make an explicit copy of a string when needed, use `let b = a + ""`.

---

## 11. Closures & Function Values (`fn`, `Fn`)

You can write inline lambdas with `=>` and pass functions as values:
- `fn(Args) -> Ret` for non-capturing function types (or `fn()` for void)
- `Fn(Args) -> Ret` when accepting capturing closures

```el
fn int apply(int val, fn(int) -> int f)
    return f(val)
end

fn int apply_cap(int val, Fn(int) -> int f)
    return f(val)
end

// Single-expression lambdas
let double = (int x) => x * 2
let add = (int x, int y) => x + y
writeln double(6), " ", add(3, 4)

// Parameter types can be inferred from the target function signature
let factor = 5
writeln apply(10, (x) => x + 1)
writeln apply_cap(10, (x) => x * factor)

// Multi-line block lambda
let calc = (int x) =>
    let y = x + 1
    return y * 2
end
writeln calc(4)                     // 10
```

*(Note: Closures cannot mutate captured outer variables or capture arena `bytes`.)*

---

## 12. Structs, Methods & Traits

### Structs & Methods

Structs group fields and methods (`self`, `mut self`, `take self`):

```el
struct User
    str name
    int age

    fn greet(self)
        writeln "Hello, ", self.name, " (", self.age, ")"
    end

    fn birthday(mut self)
        set self.age = self.age + 1
    end
end

let u = User(name: "Sanket", age: 22)
u.birthday()
u.greet()                           // Hello, Sanket (23)
writeln u                           // structs can be printed directly
```

### Traits (`trait` + `with`)

Traits define shared behavior across structs:

```el
trait Greeter
    fn greet(self)
end

struct Bot with Greeter
    str id

    fn greet(self)
        writeln "Beep, I am ", self.id
    end
end

fn welcome(Greeter g)
    g.greet()
end

let b = Bot(id: "E-01")
welcome(b)
```

---

## 13. Enums & Pattern Matching (`match`)

Enums support plain variants and typed payload variants. `match` is **compile-time exhaustive** (every variant must be handled, or include a fallback `else`):

```el
enum Shape
    Circle(f64 radius)
    Rect(f64 w, f64 h)
    Empty
end

let sh = Shape.Circle(5.0)

match sh
    case Shape.Circle(r)
        writeln 3.14 * r * r
    case Shape.Rect(w, h)
        writeln w * h
    case Shape.Empty
        writeln 0.0
end
```

---

## 14. Generics (`[T]`)

Functions, structs, and enums support generic type parameters (`[T]`, `[A, B]`):

```el
struct Box[T]
    T value
end

struct NumBox[T]
    T value

    fn T get(self)
        return self.value
    end
end

enum Maybe[T]
    Some(T val)
    None
end

fn T identity[T](take T x)
    return x
end

// Type arguments can be explicit or inferred
writeln identity[int](42), " ", identity("hi")

let b = NumBox[int](value: 10)
let Box[str] sb = Box(value: "elang")
writeln b.get(), " ", sb.value

let m = Maybe.Some(100)
match m
    case Maybe.Some(v)
        writeln "got ", v
    case Maybe.None
        writeln "empty"
end
```

---

## 15. Error Handling (`Result[T]` & `?`)

Functions that can fail return `Result[T]` using `ok(value)` or `err(message)`.

Inside a function returning `Result[...]`, the postfix `?` operator unwraps `ok(v)` or returns the `err(...)` early. It even works directly on `str` when parsing into typed numbers:

```el
fn Result[int] divide(int a, int b)
    if b == 0
        return err("cannot divide by zero")
    end
    return ok(a / b)
end

fn Result[int] read_and_double(str path)
    let text = read_file(path)?     // propagates file read errors
    let int num = text.trim()?      // parses trimmed string into int or returns err
    return ok(num * 2)
end

let r = divide(10, 2)
if r.is_ok()
    writeln r.unwrap()
else
    writeln "Error: ", r.error()
end
```

---

## 16. Arena Scratch Memory (`arena` & `bytes`)

`arena` allocates a fast bump buffer that frees everything at once when hitting `end`—useful for temporary byte buffers without per-allocation overhead.

The compiler enforces escape analysis (you cannot return or store arena `bytes` outside the `arena` block) and invalidates older `bytes` bindings if you call `.reset()`:

```el
arena scratch(4096)
    let buf = scratch.bytes(64)
    set buf[0] = 65 as u8
    writeln buf[0], " len=", buf.len()
    scratch.reset()                 // wipes arena and invalidates `buf`
end
```

---

## 17. Concurrency (`spawn`, `Chan`, `Mutex`, `RwLock`, `async`/`await`)

### OS Threads (`spawn` & `Thread[T]`)

`spawn` starts a function on a new OS thread and returns `Thread[T]`. Call `.join()` to get the result.

To prevent data races at compile time, `spawn` rejects `mut` parameters, `ptr[T]`, and sharing mutable heap containers (`list`, `map`, `bytes`, `arena`) by `read`—pass owned containers with `take`, or use `Chan[T]`, `Mutex[T]`, or `RwLock[T]`.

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
writeln t1.join() + t2.join()       // 5050
```

### Channels (`Chan[T]`)

```el
fn worker(Chan[int] ch)
    ch.send(10)
    ch.send(20)
    ch.close()
end

let ch = Chan[int]()                // or Chan[int](capacity) for bounded
let t = spawn worker(ch)

repeat v in ch
    writeln v
end
t.join()
```

Methods: `.send(val)` -> `bool`, `.recv()` -> `Result[T]`, `.try_recv()` -> `Result[T]`, `.close()`.

### Shared State (`Mutex[T]` & `RwLock[T]`)

```el
let counts = Mutex[map[str, int]]({hits: 0})
counts.lock((mut m) =>
    set m["hits"] = m["hits"] + 1
end)
let int total = counts.lock((mut m) => m["hits"])
writeln total

let cache = RwLock[int](42)
cache.set(99)
writeln cache.get()
```

### `async fn` & `await`

`async fn` returns a `Future[T]` resolved with `await`:

```el
async fn int compute(int x)
    sleep_ms(10)
    return x * 2
end

let f1 = compute(10)
let f2 = compute(20)
writeln await f1 + await f2         // 60
```

---

## 18. Low-Level Pointers & C FFI (`unsafe`, `ptr[T]`, `extern fn`)

Calling external C functions (`extern fn`) or dereferencing raw pointers (`ptr[T]`) requires an `unsafe ... end` block:

```el
extern fn i32 getpid()

let i32 x = 10
let ptr[i32] p = null_ptr()
writeln p.is_null()                 // true

unsafe
    writeln "pid=", getpid()
    set p = ptr_of(x)
    p.write(42)
    writeln p.read()                // 42

    let array[u16, 3] buf = [100, 200, 300]
    let bp = ptr_of(buf[0])
    writeln bp.offset(2).read()     // 300
end
```

---

## 19. Modules, Projects, Testing & CLI

### Multi-File Modules (`use`)

Split code across `.el` files with `use "path.el"`. The namespace defaults to the file stem (`math.el` -> `math`):

```el
// math.el
fn int add(int a, int b)
    return a + b
end
```

```el
// main.el
use "math.el"
writeln math.add(3, 4)
```

### Project & Package Manager (`elang.toml`)

```bash
elang init my_project               # Creates elang.toml, src/main.el, tests/
elang add foo --path ../foo         # Add local dependency
elang add bar --git https://...     # Add git dependency
elang install                       # Install dependencies from elang.toml
elang run                           # Runs entry file from elang.toml
```

### Built-in Tests (`test` & `assert`)

You can write `test` blocks inside `tests/*.el` or directly inside module files (`elang run` skips `test` blocks; `elang test` discovers and runs them):

```el
fn int square(int x)
    return x * x
end

test "square works"
    assert square(4) == 16
    assert square(0) == 0, "zero squared should be zero"
end
```

Run tests with:

```bash
elang test
elang test --filter square
```

### Build Profiles & Tooling

| Command / Flag | Purpose |
| --- | --- |
| `elang check file.el` | Check syntax, types, and ownership without compiling C |
| `elang run file.el -- arg1` | Dev run (`tcc` if installed, else `gcc -O0`), forwarding CLI args |
| `elang build file.el` | Safe build (`gcc -O2`, overflow + bounds checks enabled) |
| `elang build file.el --release` | Optimized build (`gcc -O3`, safety checks enabled) |
| `elang build file.el --release-unsafe` | Max speed (`gcc -O3`, strips overflow/bounds checks) |
| `elang build file.el --emit-c` | Keeps generated `.c` files for inspection |
| `elang lsp` | Starts the Language Server over stdio (used by the VS Code extension) |

---

## 20. Standard Library Quick Reference

- **Input / Output:** `write ...`, `writeln ...`, `ask()`, `ask(prompt)`
- **Math:** `abs(x)`, `min(a, b)`, `max(a, b)`, `sqrt(x)`, `pow(base, exp)`, `floor(x)`, `ceil(x)`, `round(x)`
- **Strings (`str`):** `+`, `.len()`, `.trim()`, `.split(sep)`, `.contains(sub)`, `.starts_with(pre)`, `.ends_with(suf)`, `.slice(start, end)`, `.to_int()` -> `Result[int]`
- **Integers:** `.to_str()` -> `str`
- **Lists (`list[T]`):** `.len()`, `.push(val)`, `.pop()`, `xs[i]`
- **Arrays (`array[T, N]`):** `.len()`, `arr[i]`
- **Maps (`map[K, V]`):** `.len()`, `.contains(k)`, `.get(k)` -> `Result[V]`, `.remove(k)` -> `bool`, `.keys()`, `.values()`
- **Result (`Result[T]`):** `ok(v)`, `err(msg)`, `.is_ok()`, `.unwrap()`, `.error()`
- **Files, OS & CLI:** `read_file(path)` -> `Result[str]`, `write_file(path, text)` -> `Result[bool]`, `args()` -> `list[str]`, `env(name)` -> `Result[str]`, `exit(code)`, `sleep_ms(ms)`
- **TCP Sockets:** `tcp_listen(host, port)`, `tcp_local_port(fd)`, `tcp_accept(fd)`, `tcp_connect(host, port)`, `tcp_send(fd, data)`, `tcp_recv(fd, max_bytes)`, `tcp_close(fd)`
