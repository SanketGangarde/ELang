use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

use elang::driver::{build_file, build_file_with_stats, compile_source_to_c, CompileOptions};

static COUNTER: AtomicUsize = AtomicUsize::new(1);

fn run_el(src: &str, release_unsafe: bool) -> (bool, String, String) {
    let id = COUNTER.fetch_add(1, Ordering::SeqCst);
    let tmp_dir = std::env::temp_dir().join("elang_tests");
    fs::create_dir_all(&tmp_dir).unwrap();
    let el_path = tmp_dir.join(format!("test_{}.el", id));
    let bin_path = tmp_dir.join(format!("test_{}", id));
    fs::write(&el_path, src).unwrap();

    let opts = CompileOptions {
        release_unsafe,
        emit_c: false,
        output: Some(bin_path.clone()),
        ..Default::default()
    };
    let built = build_file(&el_path, &opts).expect("build_file failed");
    let out = Command::new(&built).output().expect("failed to execute binary");

    let _ = fs::remove_file(&el_path);
    let _ = fs::remove_file(&built);

    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[test]
fn basic_syntax_variables_loops_and_conditions() {
    let src = r#"
let x = 5
set x = x + 1
writeln x
writeln "hello"
if x > 3
    writeln "yes"
else
    writeln "no"
end
repeat x < 9
    set x = x + 1
end
writeln x
"#;
    let (ok, stdout, stderr) = run_el(src, false);
    assert!(ok, "stderr: {}", stderr);
    assert_eq!(stdout, "6\nhello\nyes\n9\n");
}

#[test]
fn functions_structs_lists_and_mvs_mut() {
    let src = r#"
struct Pair
    int a
    int b
end

fn int sum_pair(Pair p)
    return p.a + p.b
end

fn append_twice(mut list[int] xs, int v)
    xs.push(v)
    xs.push(v * 2)
end

fn list[int] build_empty_and_fill()
    let list[int] out = []
    out.push(99)
    return out
end

let p = Pair(a: 4, b: 6)
writeln sum_pair(p)

let nums = [1]
append_twice(nums, 5)
repeat item in nums
    writeln item
end

let extra = build_empty_and_fill()
writeln extra[0]
"#;
    let (ok, stdout, stderr) = run_el(src, false);
    assert!(ok, "stderr: {}", stderr);
    assert_eq!(stdout, "10\n1\n5\n10\n99\n");
}

#[test]
fn rejects_mutating_read_parameter() {
    let src = r#"
fn bad(list[int] xs)
    xs.push(1)
end
"#;
    let err = compile_source_to_c(src, false).unwrap_err();
    assert!(err.contains("cannot mutate 'read' parameter"), "err: {}", err);
}

#[test]
fn rejects_use_after_take_move() {
    let src = r#"
fn consume(take str s)
    writeln s
end
let name = "hello" + "!"
consume(name)
writeln name
"#;
    let err = compile_source_to_c(src, false).unwrap_err();
    assert!(err.contains("use of moved variable"), "err: {}", err);
}

#[test]
fn rejects_arena_escape() {
    let src = r#"
fn bytes leak()
    arena a
        let b = a.bytes(16)
        return b
    end
end
"#;
    let err = compile_source_to_c(src, false).unwrap_err();
    assert!(err.contains("arena-allocated bytes"), "err: {}", err);
}

#[test]
fn rejects_extern_outside_unsafe() {
    let src = r#"
extern fn i32 getpid()
let p = getpid()
writeln p
"#;
    let err = compile_source_to_c(src, false).unwrap_err();
    assert!(err.contains("requires an 'unsafe ... end' block"), "err: {}", err);
}

#[test]
fn catches_divide_by_zero_at_runtime() {
    let src = r#"
let a = 10
let b = 0
writeln a / b
"#;
    let (ok, _stdout, stderr) = run_el(src, false);
    assert!(!ok);
    assert!(stderr.contains("division by zero"), "stderr: {}", stderr);
}

#[test]
fn catches_integer_overflow_at_runtime() {
    let src = r#"
let a = 9223372036854775807
let b = 1
writeln a + b
"#;
    let (ok, _stdout, stderr) = run_el(src, false);
    assert!(!ok);
    assert!(stderr.contains("integer overflow"), "stderr: {}", stderr);
}

#[test]
fn catches_list_out_of_bounds_at_runtime() {
    let src = r#"
let xs = [10, 20]
writeln xs[5]
"#;
    let (ok, _stdout, stderr) = run_el(src, false);
    assert!(!ok);
    assert!(stderr.contains("out of bounds"), "stderr: {}", stderr);
}

#[test]
fn arena_file_io_and_linux_extern_work() {
    let tmp_file = std::env::temp_dir().join("elang_io_test.txt");
    let tmp_str = tmp_file.to_string_lossy().replace('\\', "\\\\");
    let src = format!(
        r#"
extern fn i32 getpid()

arena scratch
    let buf = scratch.bytes(64)
    set buf[0] = 42 as u8
    writeln buf[0]
end

unsafe
    let pid = getpid()
    writeln pid > (0 as i32)
end

let w = write_file("{p}", "hello file")
writeln w.unwrap()
let r = read_file("{p}")
writeln r.unwrap()
let missing = read_file("/definitely_missing_elang_file_999.txt")
writeln missing.is_ok()
"#,
        p = tmp_str
    );
    let (ok, stdout, stderr) = run_el(&src, false);
    let _ = fs::remove_file(PathBuf::from(tmp_file));
    assert!(ok, "stderr: {}", stderr);
    assert_eq!(stdout, "42\ntrue\ntrue\nhello file\nfalse\n");
}

#[test]
fn arena_reset_wipes_old_bytes_and_rejects_dangling_use() {
    let valid_src = r#"
arena scratch(256)
    let a = scratch.bytes(16)
    set a[0] = 99 as u8
    writeln a[0]
    scratch.reset()
    let b = scratch.bytes(16)
    writeln b[0]
end
"#;
    let (ok, stdout, stderr) = run_el(valid_src, false);
    assert!(ok, "stderr: {}", stderr);
    assert_eq!(stdout, "99\n0\n");

    let bad_src = r#"
arena scratch
    let a = scratch.bytes(16)
    scratch.reset()
    writeln a[0]
end
"#;
    let err = compile_source_to_c(bad_src, false).unwrap_err();
    assert!(err.contains("after 'scratch.reset()'"), "err: {}", err);
}

#[test]
fn sized_int_literals_and_64bit_div_fastpath_work() {
    let src = r#"
fn bool is_small(i32 n)
    return 2 < n and n < 100
end

let i32 x = 5
set x = x + 3
writeln is_small(x)

// Test variable 64-bit division/modulo across small, >32-bit, and negative values
let a1 = 100
let b1 = 7
writeln a1 / b1
writeln a1 % b1

let a2 = 5000000000
let b2 = 3
writeln a2 / b2
writeln a2 % b2

let a3 = -17
let b3 = 5
writeln a3 / b3
writeln a3 % b3
"#;
    for release_unsafe in [false, true] {
        let (ok, stdout, stderr) = run_el(src, release_unsafe);
        assert!(ok, "stderr: {}", stderr);
        assert_eq!(stdout, "true\n14\n2\n1666666666\n2\n-3\n-2\n");
    }
}

#[test]
fn repeat_in_range_is_inclusive_and_write_has_no_newline() {
    let src = r#"
repeat i in 1..10
    write i
end
writeln
let int b = 99
writeln "     ", b
writeln "done: ", true, " ", 42
"#;
    let (ok, stdout, stderr) = run_el(src, false);
    assert!(ok, "stderr: {}", stderr);
    assert_eq!(stdout, "12345678910\n     99\ndone: true 42\n");
}

#[test]
fn multi_file_modules_structs_and_cycles() {
    let proj = std::env::temp_dir().join("elang_multi_mod_test");
    let _ = fs::remove_dir_all(&proj);
    fs::create_dir_all(proj.join("sub")).unwrap();

    fs::write(
        proj.join("sub/geom.el"),
        r#"
struct Point
    int x
    int y
end

fn int sum_point(Point p)
    return p.x + p.y
end
"#,
    )
    .unwrap();

    fs::write(
        proj.join("math.el"),
        r#"
use "sub/geom.el"

fn int double_sum(geom.Point p)
    return geom.sum_point(p) * 2
end

fn push_val(mut list[int] xs, int v)
    xs.push(v)
end
"#,
    )
    .unwrap();

    fs::write(
        proj.join("main.el"),
        r#"
use "math.el"
use "sub/geom.el"

let p = geom.Point(x: 3, y: 7)
writeln math.double_sum(p)

let xs = [1]
math.push_val(xs, 9)
writeln xs[1]
"#,
    )
    .unwrap();

    let out_bin = proj.join("app");
    let opts = CompileOptions {
        release_unsafe: false,
        emit_c: false,
        output: Some(out_bin.clone()),
        ..Default::default()
    };
    let stats = build_file_with_stats(&proj.join("main.el"), &opts).unwrap();
    assert_eq!(stats.compiled_modules, 3);
    let run = Command::new(&stats.output).output().unwrap();
    assert!(run.status.success());
    assert_eq!(String::from_utf8_lossy(&run.stdout), "20\n9\n");

    // Circular import check
    fs::write(proj.join("a.el"), "use \"b.el\"\nfn int f()\nreturn 1\nend\n").unwrap();
    fs::write(proj.join("b.el"), "use \"a.el\"\nfn int g()\nreturn 2\nend\n").unwrap();
    let err = build_file(&proj.join("a.el"), &opts).unwrap_err();
    assert!(err.contains("circular import detected"), "err: {}", err);

    let _ = fs::remove_dir_all(&proj);
}

#[test]
fn hundred_file_project_and_incremental_o_cache() {
    let proj = std::env::temp_dir().join("elang_100_files_test");
    let _ = fs::remove_dir_all(&proj);
    fs::create_dir_all(proj.join("mods")).unwrap();

    let mut uses = String::new();
    let mut sum_expr = String::from("0");
    for i in 0..99 {
        let mname = format!("m_{:02}", i);
        fs::write(
            proj.join(format!("mods/{}.el", mname)),
            format!("fn int val()\n    return {}\nend\n", 1),
        )
        .unwrap();
        uses.push_str(&format!("use \"mods/{}.el\"\n", mname));
        sum_expr.push_str(&format!(" + {}.val()", mname));
    }
    fs::write(
        proj.join("main.el"),
        format!("{}\nwriteln {}\n", uses, sum_expr),
    )
    .unwrap();

    let out_bin = proj.join("app100");
    let opts = CompileOptions {
        release_unsafe: false,
        emit_c: false,
        output: Some(out_bin.clone()),
        ..Default::default()
    };

    // Cold build: compiles all 100 files
    let s1 = build_file_with_stats(&proj.join("main.el"), &opts).unwrap();
    assert_eq!(s1.compiled_modules, 100);
    assert_eq!(s1.cached_modules, 0);
    let r1 = Command::new(&s1.output).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&r1.stdout), "99\n");

    // Warm build (no edits): 0 compiled, 100 cached!
    let s2 = build_file_with_stats(&proj.join("main.el"), &opts).unwrap();
    assert_eq!(s2.compiled_modules, 0);
    assert_eq!(s2.cached_modules, 100);

    // Edit ONLY m_00 body (same signature): only 1 compiled, 99 cached!
    fs::write(
        proj.join("mods/m_00.el"),
        "fn int val()\n    return 100\nend\n",
    )
    .unwrap();
    let s3 = build_file_with_stats(&proj.join("main.el"), &opts).unwrap();
    assert_eq!(s3.compiled_modules, 1);
    assert_eq!(s3.cached_modules, 99);
    let r3 = Command::new(&s3.output).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&r3.stdout), "198\n");

    let _ = fs::remove_dir_all(&proj);
}

#[test]
fn ask_input_str_numbers_and_result() {
    let tmp_dir = std::env::temp_dir().join("elang_ask_test");
    let _ = fs::remove_dir_all(&tmp_dir);
    fs::create_dir_all(&tmp_dir).unwrap();
    let el_path = tmp_dir.join("ask.el");
    let bin_path = tmp_dir.join("ask_bin");

    let src = r#"
let name = ask("Name: ")
let int age = ask("Age: ")
let i32 small = ask()
let f64 ratio = ask()
let Result[int] maybe_num = ask()
let Result[int] bad_num = ask()
let Result[str] eof_res = ask()

writeln "hi ", name, " ", age + 1, " ", small, " ", ratio
writeln maybe_num.is_ok(), " ", maybe_num.unwrap()
writeln bad_num.is_ok(), " ", bad_num.error()
writeln eof_res.is_ok()
"#;
    fs::write(&el_path, src).unwrap();
    let opts = CompileOptions {
        release_unsafe: false,
        emit_c: false,
        output: Some(bin_path.clone()),
        ..Default::default()
    };
    let built = build_file(&el_path, &opts).unwrap();

    let mut child = Command::new(&built)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    {
        let stdin = child.stdin.as_mut().unwrap();
        stdin
            .write_all(b"Ali\n25\n-7\n1.5\n42\nabc\n")
            .unwrap();
    }
    let out = child.wait_with_output().unwrap();
    let _ = fs::remove_dir_all(&tmp_dir);

    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "Name: Age: hi Ali 26 -7 1.5\ntrue 42\nfalse invalid number\nfalse\n"
    );
}

#[test]
fn break_continue_and_bitwise_operators_work() {
    let src = r#"
// Test break & continue inside inclusive range loop (with owned str in body)
repeat i in 1..10
    let tag = "n:" + "ok"
    if i == 3
        continue
    end
    if i == 6
        break
    end
    write i, " "
end
writeln

// Test break & continue inside repeat-while and repeat-in-list
let k = 0
repeat k < 10
    set k = k + 1
    if k % 2 == 0
        continue
    end
    if k > 5
        break
    end
    write k, " "
end
writeln

// Test bitwise ops: &, |, ^, ~, <<, >>
let flags = (1 << 3) | (1 << 1)
writeln flags, " ", flags & 8 != 0, " ", flags & 4 != 0
writeln flags ^ 3, " ", (flags >> 1)
let u8 b = 15
writeln ~b, " ", (b << 2) & 255
"#;
    for release_unsafe in [false, true] {
        let (ok, stdout, stderr) = run_el(src, release_unsafe);
        assert!(ok, "stderr: {}", stderr);
        assert_eq!(stdout, "1 2 4 5 \n1 3 5 \n10 true false\n9 5\n240 60\n");
    }

    // Invalid shift caught in safe mode
    let bad_shift = "let x = 1 << 70\nwriteln x\n";
    let (ok, _out, stderr) = run_el(bad_shift, false);
    assert!(!ok);
    assert!(stderr.contains("invalid << shift amount"), "stderr: {}", stderr);

    // break outside loop rejected at compile time
    let bad_break = "break\n";
    let err = compile_source_to_c(bad_break, false).unwrap_err();
    assert!(err.contains("only valid inside a 'repeat' loop"), "err: {}", err);
}

#[test]
fn fixed_size_stack_arrays_work_with_bounds_checks() {
    let src = r#"
struct Packet
    array[u8, 4] header
    int size
end

fn inc_first(mut array[int, 3] arr)
    set arr[0] = arr[0] + 10
end

fn array[int, 2] make_pair(int a, int b)
    let array[int, 2] out = [a, b]
    return out
end

let array[int, 3] nums = [1, 2, 3]
inc_first(nums)
writeln nums.len(), " ", nums[0], " ", nums[2]

repeat n in nums
    write n, " "
end
writeln

let array[u8, 4] zeros = []
set zeros[2] = 77
let pkt = Packet(header: zeros, size: 4)
writeln pkt.header[0], " ", pkt.header[2], " ", pkt.size

let p = make_pair(8, 9)
writeln p[0], " ", p[1]
"#;
    for release_unsafe in [false, true] {
        let (ok, stdout, stderr) = run_el(src, release_unsafe);
        assert!(ok, "stderr: {}", stderr);
        assert_eq!(stdout, "3 11 3\n11 2 3 \n0 77 4\n8 9\n");
    }

    // Wrong element count caught at compile time
    let bad_len = "let array[int, 3] a = [1, 2]\n";
    let err = compile_source_to_c(bad_len, false).unwrap_err();
    assert!(err.contains("expected 3 element(s)"), "err: {}", err);

    // Out-of-bounds index caught at runtime in safe mode
    let bad_idx = "let array[int, 2] a = [5, 6]\nwriteln a[2]\n";
    let (ok, _out, stderr) = run_el(bad_idx, false);
    assert!(!ok);
    assert!(stderr.contains("out of bounds"), "stderr: {}", stderr);
}

#[test]
fn string_and_cli_helpers_work() {
    let tmp_dir = std::env::temp_dir().join("elang_cli_test");
    let _ = fs::remove_dir_all(&tmp_dir);
    fs::create_dir_all(&tmp_dir).unwrap();
    let el_path = tmp_dir.join("cli.el");
    let bin_path = tmp_dir.join("cli_bin");

    let src = r#"
let raw = "  hello,elang,world  "
let trimmed = raw.trim()
writeln trimmed
writeln trimmed.contains("elang"), " ", trimmed.starts_with("hello"), " ", trimmed.ends_with("world")
writeln trimmed.slice(0, 5)

repeat part in trimmed.split(",")
    write part, "|"
end
writeln

let good = "123".to_int()
let bad = "xyz".to_int()
writeln good.is_ok(), " ", good.unwrap(), " ", bad.is_ok()

let cli = args()
writeln cli.len(), " ", cli[1], " ", cli[2]

let e = env("ELANG_TEST_VAR")
writeln e.is_ok(), " ", e.unwrap()
let missing_e = env("ELANG_MISSING_VAR_XYZ")
writeln missing_e.is_ok()

if cli[1] == "exit42"
    exit(42)
end
"#;
    fs::write(&el_path, src).unwrap();
    let opts = CompileOptions {
        release_unsafe: false,
        emit_c: false,
        output: Some(bin_path.clone()),
        ..Default::default()
    };
    let built = build_file(&el_path, &opts).unwrap();

    let out1 = Command::new(&built)
        .args(["alpha", "beta"])
        .env("ELANG_TEST_VAR", "magic")
        .output()
        .unwrap();
    assert!(out1.status.success(), "stderr: {}", String::from_utf8_lossy(&out1.stderr));
    assert_eq!(
        String::from_utf8_lossy(&out1.stdout),
        "hello,elang,world\ntrue true true\nhello\nhello|elang|world|\ntrue 123 false\n3 alpha beta\ntrue magic\nfalse\n"
    );

    let out2 = Command::new(&built)
        .args(["exit42", "ignored"])
        .env("ELANG_TEST_VAR", "magic")
        .output()
        .unwrap();
    assert_eq!(out2.status.code(), Some(42));

    let _ = fs::remove_dir_all(&tmp_dir);
}

#[test]
fn map_keys_methods_and_ownership_work() {
    let src = r#"
let map[str, int] empty = {}
writeln empty.len()

let scores = {sam: 10, alex: 20,}
set scores["sam"] = 15
set scores["maya"] = 30
writeln scores["sam"], " ", scores.len()
writeln scores.contains("alex"), " ", scores.contains("nobody")

let Result[int] found = scores.get("maya")
let Result[int] missing = scores.get("ghost")
writeln found.is_ok(), " ", found.unwrap(), " ", missing.is_ok()

writeln scores.remove("alex"), " ", scores.remove("alex"), " ", scores.contains("alex")

let int total = 0
repeat k in scores.keys()
    set total = total + scores[k]
end
writeln total

let map[str, str] profile = {
    name: "sanket",
    city: "pune",
}
writeln profile["name"], " ", profile.get("city").unwrap()

let map[int, str] codes = {200: "ok", 404: "missing"}
writeln codes[200], " ", codes.contains(404)

let m = { sanket: 1, raj: 2, jay: 5 }
writeln m[sanket]
let key_var = "raj"
writeln m[key_var]
writeln m
set m[jay] = 9
writeln m.contains(sanket), " ", m.get(jay).unwrap(), " ", m.remove(raj)
writeln m
writeln [10, 20, 30]

let list[str] direct_keys = []
repeat k in m
    direct_keys.push(k + "")
end
writeln direct_keys

let int kv_sum = 0
repeat k, v in m
    if k == "sanket"
        set kv_sum = kv_sum + v
        continue
    end
    set kv_sum = kv_sum + v * 10
end
writeln kv_sum

let int val_sum = 0
repeat v in m.values()
    set val_sum = val_sum + v
end
writeln val_sum

let int num_tag = 42
let str built = "user_" + num_tag.to_str() + "_" + "ok"
writeln built, " ", (-7).to_str()
"#;
    let (ok, out, stderr) = run_el(src, false);
    assert!(ok, "stderr: {}", stderr);
    assert_eq!(
        out,
        "0\n15 3\ntrue false\ntrue 30 false\ntrue false false\n45\nsanket pune\nok true\n1\n2\n{sanket : 1, raj : 2, jay : 5}\ntrue 9 true\n{sanket : 1, jay : 9}\n[10, 20, 30]\n[\"sanket\", \"jay\"]\n91\n10\nuser_42_ok -7\n"
    );

    // Runtime error on missing map key
    let bad_src = r#"
let m = {a: 1}
writeln m["missing"]
"#;
    let (ok2, _out2, stderr2) = run_el(bad_src, false);
    assert!(!ok2);
    assert!(stderr2.contains("map key not found"), "stderr: {}", stderr2);
}

#[test]
fn enum_choices_data_variants_and_match_work() {
    let src = r#"
enum Status
    Ok
    Pending
    Failed
end

enum Shape
    Circle(f64 radius)
    Rect(f64 w, f64 h)
    None
end

enum Msg
    Text(str body)
    Empty
end

fn f64 area(Shape s)
    match s
        case Shape.Circle(r)
            return 3.0 * r * r
        case Shape.Rect(w, h)
            return w * h
        case Shape.None
            return 0.0
    end
end

fn describe(Msg m)
    match m
        case Msg.Text(body)
            writeln "msg:", body
        else
            writeln "msg:empty"
    end
end

let st = Status.Ok
writeln st == Status.Ok, " ", st != Status.Failed

match st
    case Status.Ok
        writeln "ready"
    else
        writeln "other"
end

let c = Shape.Circle(2.0)
let r = Shape.Rect(3.0, 4.0)
let n = Shape.None
writeln c == Shape.Circle(2.0), " ", area(c), " ", area(r), " ", area(n)

let msg = Msg.Text("hi")
describe(msg)
describe(Msg.Empty)
"#;
    let (ok, out, stderr) = run_el(src, false);
    assert!(ok, "stderr: {}", stderr);
    assert_eq!(out, "true true\nready\ntrue 12 12 0\nmsg:hi\nmsg:empty\n");

    // Exhaustiveness error rejected at compile time
    let non_exhaustive = r#"
enum Color
    Red
    Green
    Blue
end

let c = Color.Red
match c
    case Color.Red
        writeln "r"
end
"#;
    let tokens = elang::lexer::tokenize(non_exhaustive).unwrap();
    let prog = elang::parser::Parser::new(tokens).parse_program().unwrap();
    let err = elang::checker::Checker::check(&prog).unwrap_err();
    assert!(
        err.message.contains("non-exhaustive 'match'"),
        "err: {}",
        err
    );
}

#[test]
fn low_level_numeric_types_and_unsafe_ptr_work() {
    let src = r#"
let i8 a = -10
let i8 b = 20
let i16 c = -1000
let u16 d = 60000
let f32 r = 2.5
let f32 r2 = 1.5 * r + 0.25
writeln a + b, " ", c / 10, " ", d + 100, " ", r2

struct Vec2
    i16 x
    i16 y
end

let v = Vec2(x: 3, y: 4)
let ptr[Vec2] vp = null_ptr()
writeln vp.is_null()

let array[u16, 3] slots = [10, 20, 30]
unsafe
    set vp = ptr_of(v)
    let addr = vp as u64
    let vp2 = addr as ptr[Vec2]
    writeln vp == vp2, " ", vp.is_null()

    let p = ptr_of(slots[0])
    writeln p.read(), " ", p.offset(2).read()
    set p[1] = 99
    p.offset(2).write(77)
    writeln slots[0], " ", slots[1], " ", slots[2]

    let raw_bytes = p as ptr[u8]
    writeln raw_bytes[0]
end

arena scratch
    let buf = scratch.bytes(4)
    unsafe
        let bp = buf.as_ptr()
        bp.write(65)
        set bp[1] = 66
        writeln buf[0], " ", bp.offset(1).read()
    end
end
"#;
    let (ok, out, stderr) = run_el(src, false);
    assert!(ok, "stderr: {}", stderr);
    assert_eq!(
        out,
        "10 -100 60100 4\ntrue\ntrue false\n10 30\n10 99 77\n10\n65 66\n"
    );

    // Overflow on i8 is caught safely at runtime
    let ov_src = r#"
let i8 x = 120
let i8 y = 20
writeln x + y
"#;
    let (ok_ov, _, stderr_ov) = run_el(ov_src, false);
    assert!(!ok_ov);
    assert!(stderr_ov.contains("integer overflow"), "stderr: {}", stderr_ov);

    // Pointer deref outside unsafe must fail at compile time
    let bad_ptr = r#"
let int x = 5
let p = ptr_of(x)
"#;
    let tokens = elang::lexer::tokenize(bad_ptr).unwrap();
    let prog = elang::parser::Parser::new(tokens).parse_program().unwrap();
    let err = elang::checker::Checker::check(&prog).unwrap_err();
    assert!(err.message.contains("unsafe"), "err: {}", err);
}

#[test]
fn struct_methods_traits_and_cross_module_dispatch_work() {
    let src = r#"
trait Greeter
    fn greet(self)
    fn int points(self)
end

trait Counter
    fn add_points(mut self, int n)
end

struct Dog with Greeter, Counter
    str name
    int score

    fn greet(self)
        writeln "Woof, ", self.name
    end

    fn int points(self)
        return self.score
    end

    fn add_points(mut self, int n)
        set self.score = self.score + n
    end
end

struct Bot with Greeter
    int id
    int level

    fn greet(self)
        writeln "Beep #", self.id
    end

    fn int points(self)
        return self.level * 10
    end
end

fn show_greeter(Greeter g)
    g.greet()
    writeln g.points()
end

fn show_twice(Greeter g)
    show_greeter(g)
end

fn boost(mut Counter c, int extra)
    c.add_points(extra)
end

let dog = Dog(name: "Rex", score: 5)
let bot = Bot(id: 7, level: 3)

dog.add_points(4)
boost(dog, 6)
show_greeter(dog)
show_twice(bot)
"#;
    let (ok, out, stderr) = run_el(src, false);
    assert!(ok, "stderr: {}", stderr);
    assert_eq!(out, "Woof, Rex\n15\nBeep #7\n30\n");

    // Cross-module trait + struct methods
    let tmp_dir = std::env::temp_dir().join("elang_trait_mod_test");
    let _ = fs::remove_dir_all(&tmp_dir);
    fs::create_dir_all(&tmp_dir).unwrap();
    fs::write(
        tmp_dir.join("common.el"),
        r#"
trait Printable
    fn show(self)
end

fn print_it(Printable p)
    p.show()
end
"#,
    )
    .unwrap();
    let main_path = tmp_dir.join("main.el");
    fs::write(
        &main_path,
        r#"
use "common.el"

struct Item with common.Printable
    str label

    fn show(self)
        writeln "item:", self.label
    end
end

let it = Item(label: "book")
common.print_it(it)
"#,
    )
    .unwrap();
    let opts = CompileOptions {
        release_unsafe: false,
        emit_c: false,
        output: Some(tmp_dir.join("main_bin")),
        ..Default::default()
    };
    let built = build_file(&main_path, &opts).unwrap();
    let mod_out = Command::new(&built).output().unwrap();
    assert!(mod_out.status.success());
    assert_eq!(String::from_utf8_lossy(&mod_out.stdout), "item:book\n");
    let _ = fs::remove_dir_all(&tmp_dir);

    // Reject struct missing a trait method
    let missing_method = r#"
trait Named
    fn str get_name(self)
end

struct Empty with Named
    int id
end
"#;
    let t1 = elang::lexer::tokenize(missing_method).unwrap();
    let p1 = elang::parser::Parser::new(t1).parse_program().unwrap();
    let e1 = elang::checker::Checker::check(&p1).unwrap_err();
    assert!(e1.message.contains("must implement method 'get_name'"), "err: {}", e1);

    // Reject calling mut self method on read parameter
    let bad_mut = r#"
struct Box
    int v
    fn inc(mut self)
        set self.v = self.v + 1
    end
end

fn try_inc(Box b)
    b.inc()
end
"#;
    let t2 = elang::lexer::tokenize(bad_mut).unwrap();
    let p2 = elang::parser::Parser::new(t2).parse_program().unwrap();
    let e2 = elang::checker::Checker::check(&p2).unwrap_err();
    assert!(e2.message.contains("cannot mutate 'read' parameter 'b'"), "err: {}", e2);
}

#[test]
fn struct_enum_printing_stdlib_threads_and_tcp_work() {
    let src = r#"
struct Point
    int x
    int y
end

enum Status
    Ok
    Code(i32 n)
end

fn int range_sum(int a, int b)
    let int s = 0
    repeat i in a..b
        set s = s + i
    end
    return s
end

fn str make_greeting(str who)
    sleep_ms(5)
    return "hi " + who
end

fn i32 tcp_client_worker(int port)
    let cfd = tcp_connect("127.0.0.1", port).unwrap()
    let sent = tcp_send(cfd, "ping").unwrap()
    let reply = tcp_recv(cfd, 64).unwrap()
    tcp_close(cfd)
    if reply == "pong"
        return sent as i32
    end
    return 0
end

// 1. Struct & Enum printing
let pt = Point(x: 10, y: 20)
let st1 = Status.Ok
let st2 = Status.Code(200)
writeln pt
writeln st1, " ", st2

// 2. Math stdlib
writeln abs(-7), " ", abs(-2.5), " ", min(9, 4), " ", max(1.5, 3.5)
writeln sqrt(16.0), " ", pow(2.0, 5.0), " ", floor(2.9), " ", ceil(2.1), " ", round(2.6)

// 3. Safe threads + join
let t1 = spawn range_sum(1, 50)
let t2 = spawn range_sum(51, 100)
writeln t1.join() + t2.join()

let name = "elang"
let t3 = spawn make_greeting(name)
writeln t3.join()

// 4. Loopback TCP socket with spawned client thread
let lfd = tcp_listen("127.0.0.1", 0).unwrap()
let port = tcp_local_port(lfd).unwrap()
let ct = spawn tcp_client_worker(port)
let sfd = tcp_accept(lfd).unwrap()
let msg = tcp_recv(sfd, 64).unwrap()
tcp_send(sfd, "pong").unwrap()
tcp_close(sfd)
tcp_close(lfd)
writeln msg, " ", ct.join()
"#;
    let (ok, out, stderr) = run_el(src, false);
    assert!(ok, "stderr: {}", stderr);
    assert_eq!(
        out,
        "Point(x: 10, y: 20)\nStatus.Ok Status.Code(200)\n7 2.5 4 3.5\n4 32 2 3 3\n5050\nhi elang\nping 4\n"
    );

    // Reject mut param in spawn & double join
    let bad_spawn_mut = r#"
fn bump(mut int x)
    set x = x + 1
end
let int n = 1
let t = spawn bump(n)
"#;
    let t1 = elang::lexer::tokenize(bad_spawn_mut).unwrap();
    let p1 = elang::parser::Parser::new(t1).parse_program().unwrap();
    let e1 = elang::checker::Checker::check(&p1).unwrap_err();
    assert!(e1.message.contains("'mut'"), "err: {}", e1);

    let bad_double_join = r#"
fn int one()
    return 1
end
let t = spawn one()
let a = t.join()
let b = t.join()
"#;
    let t2 = elang::lexer::tokenize(bad_double_join).unwrap();
    let p2 = elang::parser::Parser::new(t2).parse_program().unwrap();
    let e2 = elang::checker::Checker::check(&p2).unwrap_err();
    assert!(e2.message.contains("moved"), "err: {}", e2);
}

#[test]
fn cli_run_forwarding_and_dev_profile_work() {
    let tmp_dir = std::env::temp_dir().join("elang_cli_run_fwd_test");
    let _ = fs::remove_dir_all(&tmp_dir);
    fs::create_dir_all(&tmp_dir).unwrap();
    let el_path = tmp_dir.join("echo_args.el");
    fs::write(
        &el_path,
        r#"
let cli = args()
writeln cli.len(), ":", cli[1], ":", cli[2]
"#,
    )
    .unwrap();

    // Test Dev profile (-O0) build directly
    let dev_bin = tmp_dir.join("echo_dev");
    let opts = CompileOptions {
        profile: elang::driver::BuildProfile::Dev,
        output: Some(dev_bin.clone()),
        ..Default::default()
    };
    let built = build_file(&el_path, &opts).unwrap();
    let run = Command::new(&built).args(["hello", "123"]).output().unwrap();
    assert!(run.status.success());
    assert_eq!(String::from_utf8_lossy(&run.stdout), "3:hello:123\n");

    // Test `elang run <file> -- hello 123` using compiled CLI binary
    let cli_bin = env!("CARGO_BIN_EXE_elang");
    let cli_run = Command::new(cli_bin)
        .arg("run")
        .arg(&el_path)
        .arg("--")
        .arg("hello")
        .arg("123")
        .output()
        .unwrap();
    assert!(
        cli_run.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&cli_run.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&cli_run.stdout), "3:hello:123\n");

    let _ = fs::remove_dir_all(&tmp_dir);
}

#[test]
fn map_delete_reinsert_and_compaction_preserve_order() {
    let src = r#"
let m = {a: 1, b: 2, c: 3, d: 4, e: 5}
set m["b"] = 20
m.remove("a")
m.remove("d")
set m["a"] = 10
set m["d"] = 40
writeln m
writeln m.keys()
writeln m.values()

let list[str] iter_order = []
repeat k, v in m
    iter_order.push(k + ":" + v.to_str())
end
writeln iter_order

// Force multiple tombstone compactions on rehash across 200 entries
let map[int, int] big = {}
let i = 0
repeat i < 100
    set big[i] = i * 10
    set i = i + 1
end

// Delete 0..79 (leaving 80..99), then insert 100..199, then delete 80..89, then reinsert 0..4
set i = 0
repeat i < 80
    big.remove(i)
    set i = i + 1
end
set i = 100
repeat i < 200
    set big[i] = i * 10
    set i = i + 1
end
set i = 80
repeat i < 90
    big.remove(i)
    set i = i + 1
end
set i = 0
repeat i < 5
    set big[i] = i * 100
    set i = i + 1
end

// Expected order: 90..99, 100..199, 0..4
let list[int] expected = []
set i = 90
repeat i < 200
    expected.push(i)
    set i = i + 1
end
set i = 0
repeat i < 5
    expected.push(i)
    set i = i + 1
end

let list[int] got = []
repeat k, v in big
    got.push(k)
    if k < 5
        if v != k * 100
            writeln "VAL_MISMATCH"
        end
    else
        if v != k * 10
            writeln "VAL_MISMATCH"
        end
    end
end

let bool order_ok = got.len() == expected.len()
if order_ok
    set i = 0
    repeat i < got.len()
        if got[i] != expected[i]
            set order_ok = false
        end
        set i = i + 1
    end
end
writeln "compacted_order_ok=", order_ok, " len=", big.len()

// Clear all entries and reinsert
set i = 90
repeat i < 200
    big.remove(i)
    set i = i + 1
end
set i = 0
repeat i < 5
    big.remove(i)
    set i = i + 1
end
set big[7] = 70
set big[2] = 20
set big[9] = 90
writeln big
"#;
    let (ok, out, stderr) = run_el(src, false);
    assert!(ok, "stderr: {}", stderr);
    assert_eq!(
        out,
        "{b : 20, c : 3, e : 5, a : 10, d : 40}\n[\"b\", \"c\", \"e\", \"a\", \"d\"]\n[20, 3, 5, 10, 40]\n[\"b:20\", \"c:3\", \"e:5\", \"a:10\", \"d:40\"]\ncompacted_order_ok=true len=115\n{7 : 70, 2 : 20, 9 : 90}\n"
    );
}

#[test]
fn rejects_modifying_map_while_looping_over_it() {
    let cases = [
        r#"
let m = {a: 1, b: 2}
repeat k in m
    set m["c"] = 3
end
"#,
        r#"
let m = {a: 1, b: 2}
repeat k, v in m
    m.remove(k)
end
"#,
        r#"
fn insert_c(mut map[str, int] x)
    set x["c"] = 3
end
let m = {a: 1, b: 2}
repeat k in m
    insert_c(m)
end
"#,
        r#"
fn drop_map(take map[str, int] x)
    writeln x.len()
end
let m = {a: 1, b: 2}
repeat k, v in m
    drop_map(m)
end
"#,
        r#"
let m = {a: 1, b: 2}
repeat k in m
    set m = {}
end
"#,
        r#"
let xs = [1, 2, 3]
repeat x in xs
    xs.push(x)
end
"#,
    ];
    for (idx, src) in cases.iter().enumerate() {
        let err = compile_source_to_c(src, false)
            .expect_err(&format!("case {} should have failed to compile", idx));
        assert!(
            err.contains("while looping over it"),
            "case {} unexpected err: {}",
            idx,
            err
        );
    }
}

#[test]
fn rejects_shared_map_access_across_threads() {
    // 1. Mut param in spawn is blocked
    let mut_spawn = r#"
fn write_map(mut map[str, int] m)
    set m["a"] = 1
end
let m = {x: 0}
let t = spawn write_map(m)
"#;
    let err1 = compile_source_to_c(mut_spawn, false).unwrap_err();
    assert!(err1.contains("'mut'"), "err1: {}", err1);

    // 2. Read borrow of map in spawn is blocked (prevents racing with parent writes)
    let read_spawn = r#"
fn read_map(map[str, int] m)
    writeln m["x"]
end
let m = {x: 0}
let t = spawn read_map(m)
set m["y"] = 2
"#;
    let err2 = compile_source_to_c(read_spawn, false).unwrap_err();
    assert!(err2.contains("'take'"), "err2: {}", err2);

    // 3. Two threads both trying to take ownership of one map is blocked
    let two_threads = r#"
fn int write_one(take map[str, int] m, int v)
    set m["k"] = v
    return m.len()
end
let m = {x: 0}
let t1 = spawn write_one(m, 1)
let t2 = spawn write_one(m, 2)
"#;
    let err3 = compile_source_to_c(two_threads, false).unwrap_err();
    assert!(err3.contains("use of moved variable"), "err3: {}", err3);

    // 4. Exclusive ownership transfer via `take` into one thread works safely
    let safe_move = r#"
fn map[str, int] add_entry(take map[str, int] m)
    set m["worker"] = 99
    return m
end
let m = {init: 1}
let t = spawn add_entry(m)
let updated = t.join()
writeln updated
"#;
    let (ok, out, stderr) = run_el(safe_move, false);
    assert!(ok, "stderr: {}", stderr);
    assert_eq!(out, "{init : 1, worker : 99}\n");

    // 5. Owned str moved into spawn runs safely and blocks parent reuse
    let read_str_spawn = r#"
fn str tag_it(str s)
    return "[" + s + "]"
end
let s = "hello" + "_world"
let t = spawn tag_it(s)
let res = t.join()
writeln res
"#;
    let (ok2, out2, stderr2) = run_el(read_str_spawn, false);
    assert!(ok2, "stderr: {}", stderr2);
    assert_eq!(out2, "[hello_world]\n");

    let reuse_str_spawn = r#"
fn str tag_it(str s)
    return "[" + s + "]"
end
let s = "hello" + "_world"
let t = spawn tag_it(s)
writeln s
"#;
    let err4 = compile_source_to_c(reuse_str_spawn, false).unwrap_err();
    assert!(err4.contains("use of moved variable"), "err4: {}", err4);
}

#[test]
fn safe_mode_stops_on_all_overflow_and_bounds_errors() {
    let overflow_cases = [
        ("integer overflow on +", "let a = 9223372036854775807\nlet b = 1\nwriteln a + b\n"),
        ("integer overflow on -", "let a = -9223372036854775807 - 1\nlet b = 1\nwriteln a - b\n"),
        ("integer overflow on *", "let a = 3037000500\nlet b = 3037000500\nwriteln a * b\n"),
        ("integer overflow on negation", "let a = -9223372036854775807 - 1\nwriteln -a\n"),
        ("integer overflow on /", "let a = -9223372036854775807 - 1\nlet b = -1\nwriteln a / b\n"),
        ("integer overflow on +", "let i8 a = 120\nlet i8 b = 20\nwriteln a + b\n"),
        ("integer overflow on negation", "let i8 a = -128\nwriteln -a\n"),
        ("integer overflow on -", "let u8 a = 0\nlet u8 b = 1\nwriteln a - b\n"),
        ("invalid << shift amount", "let a = 1\nlet b = 64\nwriteln a << b\n"),
    ];
    for (idx, (expected_err, src)) in overflow_cases.iter().enumerate() {
        let (ok, _out, stderr) = run_el(src, false);
        assert!(!ok, "overflow case {} unexpectedly succeeded", idx);
        assert!(
            stderr.contains(expected_err),
            "overflow case {} expected '{}', got: {}",
            idx,
            expected_err,
            stderr
        );
    }

    let oob_cases = [
        ("out of bounds", "let xs = [10, 20, 30]\nwriteln xs[3]\n"),
        ("out of bounds", "let xs = [10, 20, 30]\nset xs[-1] = 99\n"),
        ("out of bounds", "let array[int, 3] a = [1, 2, 3]\nwriteln a[3]\n"),
        ("out of bounds", "let array[int, 3] a = [1, 2, 3]\nset a[5] = 7\n"),
        ("out of bounds", "arena ar\n    let b = ar.bytes(4)\n    writeln b[4]\nend\n"),
        ("out of bounds", "arena ar\n    let b = ar.bytes(4)\n    set b[-1] = 1 as u8\nend\n"),
        ("out of bounds", "let s = \"abc\"\nwriteln s[3]\n"),
        ("out of bounds", "let s = \"abc\"\nwriteln s.slice(1, 5)\n"),
    ];
    for (idx, (expected_err, src)) in oob_cases.iter().enumerate() {
        let (ok, _out, stderr) = run_el(src, false);
        assert!(!ok, "oob case {} unexpectedly succeeded", idx);
        assert!(
            stderr.contains(expected_err),
            "oob case {} expected '{}', got: {}",
            idx,
            expected_err,
            stderr
        );
    }
}

#[test]
fn generics_functions_structs_enums_and_modules_work() {
    let src = r#"
struct Box[T]
    T value
end

struct NumBox[T]
    T value

    fn T get(self)
        return self.value
    end

    fn set_val(mut self, v: T)
        set self.value = v
    end
end

struct Pair[A, B]
    A first
    B second
end

enum Maybe[T]
    Some(T val)
    None
end

fn T id[T](take x: T)
    return x
end

fn T first_copy[T](list[T] xs, T fallback)
    if xs.len() > 0
        return xs[0]
    end
    return fallback
end

fn Box[T] wrap_box[T](take T v)
    return Box[T](value: v)
end

fn T unbox_copy[T](Box[T] b)
    return b.value
end

// 1. Generic functions (explicit and inferred, `take x: T` and `T x`)
writeln id[int](42), " ", id("hi")
let nums = [7, 8, 9]
let list[int] empty_nums = []
writeln first_copy(nums, 0), " ", first_copy(empty_nums, 99)

// 2. Generic structs & methods (explicit, annotation-inferred, field-inferred, owned str)
let b1 = NumBox[int](value: 10)
set b1.value = 11
b1.set_val(25)
let Box[str] b2 = Box(value: "el" + "ang")
let b3 = wrap_box(99)
writeln b1.get(), " ", b2.value, " ", unbox_copy(b3)

let p = Pair[str, int](first: "age", second: 22)
writeln p.first, "=", p.second

// 3. Generic enums & exhaustive match (explicit, inferred from expected, inferred from arg)
let m1 = Maybe[int].Some(100)
let Maybe[int] m2 = Maybe.None
let m3 = Maybe.Some("ok")
let Maybe[str] m4 = Maybe[str].None

match m1
    case Maybe.Some(v)
        writeln "m1=", v
    case Maybe.None
        writeln "m1=none"
end

match m2
    case Maybe[int].Some(v)
        writeln "m2=", v
    case Maybe[int].None
        writeln "m2=none"
end

match m3
    case Maybe.Some(s)
        writeln "m3=", s
    else
        writeln "m3=other"
end

// 4. Generic spawn
let t = spawn id[int](123)
writeln "spawn=", t.join()
"#;
    let (ok, out, stderr) = run_el(src, false);
    assert!(ok, "stderr: {}", stderr);
    assert_eq!(
        out,
        "42 hi\n7 99\n25 elang 99\nage=22\nm1=100\nm2=none\nm3=ok\nspawn=123\n"
    );

    // Cross-module generics test
    let tmp_dir = std::env::temp_dir().join("elang_generics_mod_test");
    let _ = fs::remove_dir_all(&tmp_dir);
    fs::create_dir_all(&tmp_dir).unwrap();
    fs::write(
        tmp_dir.join("genmod.el"),
        r#"
struct Holder[T]
    T item
    fn T read_item(self)
        return self.item
    end
end

enum Opt[T]
    Just(T val)
    Empty
end

fn T echo[T](x: T)
    return x
end
"#,
    )
    .unwrap();
    let main_path = tmp_dir.join("main.el");
    fs::write(
        &main_path,
        r#"
use "genmod.el"

struct LocalTag
    int code
end

let h = genmod.Holder[int](item: 77)
let t = genmod.echo(LocalTag(code: 5))
let genmod.Opt[str] o = genmod.Opt[str].Just("cross")
match o
    case genmod.Opt.Just(v)
        writeln h.read_item(), " ", t.code, " ", v
    case genmod.Opt.Empty
        writeln "empty"
end
"#,
    )
    .unwrap();
    let bin = build_file(
        &main_path,
        &CompileOptions {
            output: Some(tmp_dir.join("main_bin")),
            ..Default::default()
        },
    )
    .unwrap();
    let run = Command::new(&bin).output().unwrap();
    assert!(run.status.success(), "stderr: {}", String::from_utf8_lossy(&run.stderr));
    assert_eq!(String::from_utf8_lossy(&run.stdout), "77 5 cross\n");
    let _ = fs::remove_dir_all(&tmp_dir);

    // Error cases: wrong type arg count, uninferable type arg, missing type arg on field/let
    let err1 = compile_source_to_c("enum M[T]\n    None\nend\nlet x = M.None\n", false).unwrap_err();
    assert!(err1.contains("cannot infer type argument"), "err1: {}", err1);

    let err2 = compile_source_to_c("struct B[T]\n    T x\nend\nlet B b = B[int](x: 1)\n", false).unwrap_err();
    assert!(err2.contains("requires type arguments"), "err2: {}", err2);

    let err3 = compile_source_to_c("fn T id[T](T x)\n    return x\nend\nwriteln id[int, str](1)\n", false).unwrap_err();
    assert!(err3.contains("expects 1 type argument"), "err3: {}", err3);
}

#[test]
fn closures_and_lambdas_work() {
    let src = r#"
fn int apply(int val, fn(int) -> int f)
    return f(val)
end

fn int apply_cap(int val, Fn(int) -> int f)
    return f(val)
end

fn int square(int n)
    return n * n
end

fn fn(int) -> int make_adder(int base, str tag)
    let msg = "tag:" + tag
    return (int x) => x + base + msg.len()
end

fn run_once(fn() cb)
    cb()
end

// 1. Single-expression & multi-param & zero-param lambdas
let double = (int x) => x * 2
let add = (int x, int y) => x + y
let answer = () => 42
writeln "basic=", double(6), " ", add(3, 4), " ", answer()

// 2. Parameter type inference + capture + loop temp cleanup
let factor = 5
let prefix = "hi" + "!"
let inferred = apply(10, (x) => x + 1)
let captured = apply_cap(10, (x) => x * factor + prefix.len())
writeln "inferred=", inferred, " captured=", captured

// 3. Multi-line block lambda (both inferred return and void lambda)
let calc = (int x) =>
    let y = x + 1
    return y * 2
end
writeln "calc=", calc(4)

run_once(() =>
    writeln "void_cb"
end)

// 4. Returning closure with owned captures + immediate call
let add10 = make_adder(10, "ok")
writeln "ret=", add10(5), " imm=", make_adder(20, "x")(2)

// 5. List of closures (constant + variable index) & named function passed as value
let idx = 1
let list[fn(int) -> int] ops = [(int x) => x + 1, (int x) => x * 10]
writeln "list=", ops[0](5), " ", ops[idx](5), " named=", apply(7, square)

// 6. Calling apply repeatedly with temporary capturing lambdas
let total = 0
repeat i in 1..100
    set total = total + apply(i, (x) => x + factor)
end
writeln "loop_total=", total
"#;
    let (ok, out, stderr) = run_el(src, false);
    assert!(ok, "stderr: {}", stderr);
    assert_eq!(
        out,
        "basic=12 7 42\ninferred=11 captured=53\ncalc=10\nvoid_cb\nret=21 imm=27\nlist=6 50 named=49\nloop_total=5550\n"
    );

    // Error cases: mutating captured outer variable, capturing arena bytes, uninferable lambda param
    let err_mut = compile_source_to_c(
        "let x = 1\nlet f = (int y) =>\n    set x = x + y\n    return x\nend\n",
        false,
    )
    .unwrap_err();
    assert!(err_mut.contains("captured"), "err_mut: {}", err_mut);

    let err_arena = compile_source_to_c(
        "arena scratch\n    let b = scratch.bytes(4)\n    let f = (int i) => b[i]\nend\n",
        false,
    )
    .unwrap_err();
    assert!(err_arena.contains("bytes"), "err_arena: {}", err_arena);

    let err_infer = compile_source_to_c("let f = (x) => x + 1\n", false).unwrap_err();
    assert!(err_infer.contains("cannot infer type for closure parameter"), "err_infer: {}", err_infer);
}

#[test]
fn question_mark_error_propagation_works() {
    let tmp_dir = std::env::temp_dir().join("elang_try_op_test");
    let _ = fs::remove_dir_all(&tmp_dir);
    fs::create_dir_all(&tmp_dir).unwrap();
    let ok_path = tmp_dir.join("num.txt");
    let bad_path = tmp_dir.join("bad.txt");
    let missing_path = tmp_dir.join("missing.txt");
    fs::write(&ok_path, "  21 \n").unwrap();
    fs::write(&bad_path, "abc\n").unwrap();

    let src = format!(
        r#"
fn Result[int] double_file(str path)
    let scratch = "owned:" + path
    let text = read_file(path)?
    let int num = text.trim()?
    return ok(num * 2 + scratch.len() - scratch.len())
end

fn Result[int] double_file_chain(str path)
    let int n = read_file(path)?.trim()?
    return ok(n * 2)
end

fn Result[int] double_file_to_int(str path)
    let n = read_file(path)?.trim().to_int()?
    return ok(n * 2)
end

fn Result[f64] parse_double(str s)
    let f64 v = s.trim()?
    return ok(v * 2.0)
end

fn int run_cb(str p, Fn(str) -> Result[int] cb)
    let r = cb(p)
    if r.is_ok()
        return r.unwrap()
    end
    return -1
end

let r1 = double_file("{ok}")
let r2 = double_file_chain("{ok}")
let r3 = double_file_to_int("{ok}")
let r4 = double_file("{bad}")
let r5 = double_file_chain("{missing}")
let r6 = parse_double(" 3.5 ")
let c_ok = run_cb("{ok}", (str p) =>
    let int n = read_file(p)?.trim()?
    return ok(n + 1)
end)
let c_err = run_cb("{missing}", (str p) =>
    let int n = read_file(p)?.trim()?
    return ok(n + 1)
end)

writeln "r1=", r1.unwrap(), " r2=", r2.unwrap(), " r3=", r3.unwrap()
writeln "r4_ok=", r4.is_ok(), " r4_err=", r4.error()
writeln "r5_ok=", r5.is_ok()
writeln "r6=", r6.unwrap()
writeln "cb=", c_ok, " ", c_err
"#,
        ok = ok_path.display(),
        bad = bad_path.display(),
        missing = missing_path.display(),
    );

    let (ok, out, stderr) = run_el(&src, false);
    let _ = fs::remove_dir_all(&tmp_dir);
    assert!(ok, "stderr: {}", stderr);
    assert_eq!(
        out,
        "r1=42 r2=42 r3=42\nr4_ok=false r4_err=invalid integer\nr5_ok=false\nr6=7\ncb=22 -1\n"
    );

    // Error cases
    let err_top = compile_source_to_c("let x = read_file(\"a.txt\")?\n", false).unwrap_err();
    assert!(err_top.contains("Result[...]"), "err_top: {}", err_top);

    let err_non_res = compile_source_to_c(
        "fn Result[int] bad()\n    let int x = 42?\n    return ok(x)\nend\n",
        false,
    )
    .unwrap_err();
    assert!(err_non_res.contains("requires a 'Result[...]'"), "err_non_res: {}", err_non_res);

    let err_str_target = compile_source_to_c(
        "fn Result[str] bad(str s)\n    let str x = s.trim()?\n    return ok(x)\nend\n",
        false,
    )
    .unwrap_err();
    assert!(err_str_target.contains("Result[...]"), "err_str_target: {}", err_str_target);
}

#[test]
fn channels_across_threads_work() {
    let src = r#"
fn worker(Chan[int] ch)
    ch.send(10)
    ch.send(20)
    ch.send(30)
    ch.close()
end

fn Result[int] sum_first_two(Chan[int] ch)
    let a = ch.recv()?
    let b = ch.recv()?
    return ok(a + b)
end

fn str_producer(Chan[str] ch, int count)
    repeat i in 1..count
        let msg = "item:" + i.to_str()
        ch.send(msg)
    end
end

// 1. Unbounded channel + worker + recv()? + repeat-in-chan
let ch = Chan[int]()
let empty_try = ch.try_recv()
writeln "empty_ok=", empty_try.is_ok(), " err=", empty_try.error()

let t = spawn worker(ch)
let s2 = sum_first_two(ch).unwrap()
let rest = 0
repeat v in ch
    set rest = rest + v
end
t.join()
writeln "s2=", s2, " rest=", rest

let closed_try = ch.try_recv()
writeln "closed_ok=", closed_try.is_ok(), " send_closed=", ch.send(99)

// 2. Bounded channel + multiple spawned producers + owned strings (drain concurrently!)
let sch = Chan[str](2)
let p1 = spawn str_producer(sch, 3)
let p2 = spawn str_producer(sch, 2)

let nmsgs = 0
let total_len = 0
repeat i in 1..5
    let m = sch.recv().unwrap()
    set nmsgs = nmsgs + 1
    set total_len = total_len + m.len()
end
p1.join()
p2.join()
sch.close()
writeln "nmsgs=", nmsgs, " total_len=", total_len

// Sending owned value to closed channel returns false without crashing/leaking
let late = "late_" + "msg"
writeln "send_after_close=", sch.send(late)
"#;
    let (ok, out, stderr) = run_el(src, false);
    assert!(ok, "stderr: {}", stderr);
    assert_eq!(
        out,
        "empty_ok=false err=channel empty\ns2=30 rest=30\nclosed_ok=false send_closed=false\nnmsgs=5 total_len=30\nsend_after_close=false\n"
    );

    // Error cases: Chan[ptr[int]], use after move into ch.send(s)
    let err_ptr = compile_source_to_c("let c = Chan[ptr[int]]()\n", false).unwrap_err();
    assert!(err_ptr.contains("Chan[T]"), "err_ptr: {}", err_ptr);

    let err_moved = compile_source_to_c(
        "let c = Chan[str]()\nlet s = \"a\" + \"b\"\nc.send(s)\nwriteln s\n",
        false,
    )
    .unwrap_err();
    assert!(err_moved.contains("use of moved variable"), "err_moved: {}", err_moved);
}

#[test]
fn mutex_and_rwlock_shared_state_works() {
    let src = r#"
fn hit_worker(Mutex[map[str, int]] counts, str tag, int n)
    repeat i in 1..n
        counts.lock((mut m) =>
            set m["hits"] = m["hits"] + 1
            if not m.contains(tag)
                set m[tag] = 0
            end
            set m[tag] = m[tag] + 1
        end)
    end
end

fn reader_worker(RwLock[map[str, int]] cache, int times)
    let sum = 0
    repeat i in 1..times
        let int v = cache.read((m) => m["a"])
        set sum = sum + v
    end
    cache.write((mut m) =>
        set m["readers"] = m["readers"] + 1
    end)
end

// 1. Shared locked map across threads via Mutex
let counts = Mutex[map[str, int]]({hits: 0})
let t1 = spawn hit_worker(counts, "w1", 25)
let t2 = spawn hit_worker(counts, "w2", 25)
t1.join()
t2.join()

let int hits = counts.lock((mut m) => m["hits"])
let int w1 = counts.lock((mut m) => m["w1"])
let int w2 = counts.lock((mut m) => m["w2"])
writeln "hits=", hits, " w1=", w1, " w2=", w2

// Capture outer variable inside lock callback
let bonus = 7
let int with_bonus = counts.lock((mut m) => m["hits"] + bonus)
writeln "bonus=", with_bonus

// 2. Shared RwLock map (concurrent read + exclusive write)
let cache = RwLock[map[str, int]]({a: 10, readers: 0})
let r1 = spawn reader_worker(cache, 20)
let r2 = spawn reader_worker(cache, 20)
r1.join()
r2.join()
cache.write((mut m) =>
    set m["a"] = m["a"] + 5
end)
writeln "rw=", cache.read((m) => m["a"]), " readers=", cache.read((m) => m["readers"])

// 3. .get() / .set() shortcuts on Mutex[str] and RwLock[int]
let msg = Mutex[str]("hello")
writeln "msg1=", msg.get()
msg.set("updated_" + "ok")
writeln "msg2=", msg.get()

let num = RwLock[int](42)
num.set(99)
writeln "num=", num.get()
"#;
    let (ok, out, stderr) = run_el(src, false);
    assert!(ok, "stderr: {}", stderr);
    assert_eq!(
        out,
        "hits=50 w1=25 w2=25\nbonus=57\nrw=15 readers=2\nmsg1=hello\nmsg2=updated_ok\nnum=99\n"
    );

    // Error cases
    let err_rw_mut = compile_source_to_c(
        "let rw = RwLock[map[str, int]]({a: 1})\nrw.read((mut m) =>\n    set m[\"a\"] = 2\nend)\n",
        false,
    )
    .unwrap_err();
    assert!(err_rw_mut.contains("RwLock.read"), "err_rw_mut: {}", err_rw_mut);

    let err_missing_mut = compile_source_to_c(
        "let mtx = Mutex[map[str, int]]({a: 1})\nmtx.lock((m) =>\n    set m[\"a\"] = 2\nend)\n",
        false,
    )
    .unwrap_err();
    assert!(err_missing_mut.contains("mark it 'mut'"), "err_missing_mut: {}", err_missing_mut);

    let err_moved = compile_source_to_c(
        "let s = \"a\" + \"b\"\nlet m = Mutex[str](s)\nwriteln s\n",
        false,
    )
    .unwrap_err();
    assert!(err_moved.contains("use of moved variable"), "err_moved: {}", err_moved);
}

#[test]
fn all_advanced_features_integration_work() {
    let src = r#"
struct Job[T]
    T payload
end

enum Packet[T]
    Item(T data)
    Done
end

fn R map_val[T, R](T val, fn(T) -> R cb)
    return cb(val)
end

fn Result[int] parse_job(Job[str] j)
    let int n = j.payload.trim()?
    return ok(n)
end

fn worker(Chan[Packet[Job[str]]] ch, Mutex[map[str, int]] stats, RwLock[int] errs)
    repeat pkt in ch
        match pkt
            case Packet.Item(job)
                let res = parse_job(job)
                if res.is_ok()
                    let v = res.unwrap()
                    stats.lock((mut m) =>
                        set m["sum"] = m["sum"] + v
                        set m["ok"] = m["ok"] + 1
                    end)
                else
                    errs.write((mut e) =>
                        set e = e + 1
                    end)
                end
            case Packet.Done
                break
        end
    end
end

// Generic function with inferred closure parameter + capture
let base = 5
let doubled = map_val(10, (x) => x * 2 + base)
writeln "gen_cb=", doubled

// Channel of generic enum wrapping generic struct + Mutex[map] + RwLock + '?' parsing
let ch = Chan[Packet[Job[str]]]()
let stats = Mutex[map[str, int]]({sum: 0, ok: 0})
let errs = RwLock[int](0)

let w1 = spawn worker(ch, stats, errs)
let w2 = spawn worker(ch, stats, errs)

ch.send(Packet[Job[str]].Item(Job[str](payload: " 15 ")))
ch.send(Packet[Job[str]].Item(Job[str](payload: "bad")))
ch.send(Packet[Job[str]].Item(Job[str](payload: "27\n")))
ch.close()

w1.join()
w2.join()

writeln "sum=", stats.lock((mut m) => m["sum"]), " ok=", stats.lock((mut m) => m["ok"]), " errs=", errs.get()

// Edge cases check across all 5 features:
// 1. Struct field holding closure called as btn.cb(5) and (btn.cb)(5)
struct Button
    fn(int) -> int cb
end
let btn = Button(cb: (int x) => x * 3)
writeln "btn=", btn.cb(5), " ", (btn.cb)(4)

// 2. Nested closure returning closure & capturing mut param
fn int mut_cap(mut int x)
    let f = (int y) => x + y
    set x = x + 10
    return f(1) + x
end
let make_mul = (int k) => (int n) => k * n
let times4 = make_mul(4)
let base_m = 5
writeln "nested=", times4(6), " mutcap=", mut_cap(base_m)

// 3. '?' with f32, u8 bounds error, and inside Mutex.lock
fn Result[f32] parse_f32(str s)
    let f32 v = s.trim()?
    return ok(v * 2.0)
end
fn Result[u8] parse_u8(str s)
    let u8 b = s.trim()?
    return ok(b)
end
let mtx_nums = Mutex[map[str, str]]({good: "12", bad: "300"})
let lock_ok = mtx_nums.lock((mut m) =>
    let int n = m["good"].trim()?
    return ok(n + 1)
end)
let lock_err = mtx_nums.lock((mut m) =>
    let u8 b = m["bad"].trim()?
    return ok(b)
end)
writeln "f32=", parse_f32(" 1.5 ").unwrap(), " u8_over=", parse_u8("300").is_ok(), " l_ok=", lock_ok.unwrap(), " l_err=", lock_err.is_ok()
"#;
    let (ok, out, stderr) = run_el(src, false);
    assert!(ok, "stderr: {}", stderr);
    assert_eq!(
        out,
        "gen_cb=25\nsum=42 ok=2 errs=1\nbtn=15 12\nnested=24 mutcap=21\nf32=3 u8_over=false l_ok=13 l_err=false\n"
    );
}

#[test]
fn async_fn_and_await_work() {
    let src = r#"
async fn int compute(int x, int delay)
    sleep_ms(delay)
    return x * 2
end

async fn Result[str] load(str label)
    sleep_ms(5)
    return ok("hi:" + label)
end

async fn Result[str] pipeline(str label)
    let f = load(label)
    let msg = (await f)?
    return ok(msg + "!")
end

async fn notify(Chan[int] ch, Mutex[map[str, int]] stats, int val)
    ch.send(val)
    stats.lock((mut m) =>
        set m["n"] = m["n"] + 1
    end)
end

async fn T async_echo[T](take T val)
    return val
end

// 1. Concurrent async futures + await expression arithmetic
let f1 = compute(10, 15)
let f2 = compute(20, 5)
writeln "sum=", await f1 + await f2

// 2. Async Result + nested await + '?' propagation
let res = await pipeline("elang")
writeln "pipe=", res.unwrap()

// 3. Direct await without temporary var + void async fn with Chan & Mutex
let ch = Chan[int]()
let stats = Mutex[map[str, int]]({n: 0})
let nf = notify(ch, stats, 77)
await nf
let recv_v = ch.recv().unwrap()
writeln "direct=", await compute(3, 1), " ch=", recv_v, " stats=", stats.lock((mut m) => m["n"])

// 4. Generic async fn + unawaited Future cleanup at scope exit
let ge = await async_echo[str]("hello_" + "gen")
let _unused = load("drop_me")
writeln "gen=", ge
"#;
    let (ok, out, stderr) = run_el(src, false);
    assert!(ok, "stderr: {}", stderr);
    assert_eq!(
        out,
        "sum=60\npipe=hi:elang!\ndirect=6 ch=77 stats=1\ngen=hello_gen\n"
    );

    // Error cases
    let err_double = compile_source_to_c(
        "async fn int one()\n    return 1\nend\nlet f = one()\nlet a = await f\nlet b = await f\n",
        false,
    )
    .unwrap_err();
    assert!(err_double.contains("use of moved variable"), "err_double: {}", err_double);

    let err_non_fut = compile_source_to_c("let x = await 42\n", false).unwrap_err();
    assert!(err_non_fut.contains("Future[...]"), "err_non_fut: {}", err_non_fut);

    let err_main = compile_source_to_c("async fn main()\n    writeln 1\nend\n", false).unwrap_err();
    assert!(err_main.contains("async"), "err_main: {}", err_main);

    let err_mut = compile_source_to_c(
        "async fn bump(mut int x)\n    set x = x + 1\nend\nlet n = 1\nlet f = bump(n)\n",
        false,
    )
    .unwrap_err();
    assert!(err_mut.contains("'mut'"), "err_mut: {}", err_mut);

    let err_spawn_async = compile_source_to_c(
        "async fn int one()\n    return 1\nend\nlet t = spawn one()\n",
        false,
    )
    .unwrap_err();
    assert!(err_spawn_async.contains("async"), "err_spawn_async: {}", err_spawn_async);
}

#[test]
fn lsp_diagnostics_hover_completion_and_definition_work() {
    use elang::lsp::{parse_json, Json, LspState};
    use std::io::Write;
    use std::process::Stdio;

    let tmp_dir = std::env::temp_dir().join("elang_lsp_test");
    let _ = fs::remove_dir_all(&tmp_dir);
    fs::create_dir_all(&tmp_dir).unwrap();
    let main_path = tmp_dir.join("app.el");
    let src = "\
async fn int compute(int x)
    return x * 2
end
let ch = Chan[int]()
let mtx = Mutex[map[str, int]]({a: 1})
let f = compute(5)
let int val = await f
writeln val
";
    fs::write(&main_path, src).unwrap();
    let uri = format!("file://{}", main_path.display());

    // 1. In-process LspState check (diagnostics, hover, completion, definition)
    let mut state = LspState::default();
    let diags = state.update_doc(&uri, src.to_string());
    assert!(diags.iter().all(|(_, d)| d.is_empty()), "unexpected diags: {:?}", diags);

    let hover_fn = state.hover(&uri, 5, 10).expect("hover compute");
    assert!(hover_fn.contains("async fn int compute"), "hover_fn: {}", hover_fn);

    let hover_ch = state.hover(&uri, 3, 5).expect("hover ch");
    assert!(hover_ch.contains("Chan[int]"), "hover_ch: {}", hover_ch);

    let (def_path, def_span) = state.definition(&uri, 5, 10).expect("def compute");
    assert_eq!(def_path.file_name().unwrap(), "app.el");
    assert_eq!(def_span.line, 1);

    // Dot completion even with partial syntax error mid-line!
    let mut broken_dot = src.to_string();
    broken_dot.push_str("ch.\n");
    let err_diags = state.update_doc(&uri, broken_dot);
    assert!(err_diags.iter().any(|(_, d)| !d.is_empty()), "expected syntax error diag");
    let ch_dot_items = state.completion(&uri, 8, 3);
    assert!(ch_dot_items.iter().any(|it| it.label == "send"), "missing .send completion");
    assert!(ch_dot_items.iter().any(|it| it.label == "recv"), "missing .recv completion");

    // 2. End-to-end subprocess JSON-RPC stdio check with `elang lsp`
    let frame = |j: &Json| -> Vec<u8> {
        let s = j.to_json_string();
        format!("Content-Length: {}\r\n\r\n{}", s.len(), s).into_bytes()
    };
    let bin = env!("CARGO_BIN_EXE_elang");
    let mut child = Command::new(bin)
        .arg("lsp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    {
        let stdin = child.stdin.as_mut().unwrap();
        stdin
            .write_all(&frame(&Json::obj(vec![
                ("jsonrpc", Json::Str("2.0".into())),
                ("id", Json::Num(1.0)),
                ("method", Json::Str("initialize".into())),
                ("params", Json::obj(vec![])),
            ])))
            .unwrap();
        stdin
            .write_all(&frame(&Json::obj(vec![
                ("jsonrpc", Json::Str("2.0".into())),
                ("method", Json::Str("textDocument/didOpen".into())),
                (
                    "params",
                    Json::obj(vec![(
                        "textDocument",
                        Json::obj(vec![
                            ("uri", Json::Str(uri.clone())),
                            ("languageId", Json::Str("elang".into())),
                            ("version", Json::Num(1.0)),
                            ("text", Json::Str(src.to_string())),
                        ]),
                    )]),
                ),
            ])))
            .unwrap();
        stdin
            .write_all(&frame(&Json::obj(vec![
                ("jsonrpc", Json::Str("2.0".into())),
                ("id", Json::Num(2.0)),
                ("method", Json::Str("textDocument/hover".into())),
                (
                    "params",
                    Json::obj(vec![
                        ("textDocument", Json::obj(vec![("uri", Json::Str(uri.clone()))])),
                        (
                            "position",
                            Json::obj(vec![
                                ("line", Json::Num(4.0)),
                                ("character", Json::Num(5.0)),
                            ]),
                        ),
                    ]),
                ),
            ])))
            .unwrap();
        stdin
            .write_all(&frame(&Json::obj(vec![
                ("jsonrpc", Json::Str("2.0".into())),
                ("id", Json::Num(3.0)),
                ("method", Json::Str("shutdown".into())),
            ])))
            .unwrap();
        stdin
            .write_all(&frame(&Json::obj(vec![
                ("jsonrpc", Json::Str("2.0".into())),
                ("method", Json::Str("exit".into())),
            ])))
            .unwrap();
    }
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success(), "lsp exited {:?}", output.status);
    let out_str = String::from_utf8_lossy(&output.stdout);
    assert!(out_str.contains("elang-lsp"), "missing initialize response: {}", out_str);
    assert!(out_str.contains("Mutex[map[str, int]]"), "missing hover type in lsp output: {}", out_str);
    let _ = parse_json("{\"ok\":true}").unwrap();
    let _ = fs::remove_dir_all(&tmp_dir);
}

#[test]
fn test_runner_and_package_manager_work() {
    let tmp_root = std::env::temp_dir().join("elang_pkg_and_test_runner");
    let _ = fs::remove_dir_all(&tmp_root);
    let lib_dir = tmp_root.join("mathpkg");
    let app_dir = tmp_root.join("myapp");
    fs::create_dir_all(lib_dir.join("src")).unwrap();
    fs::create_dir_all(&app_dir).unwrap();

    // 1. Create reusable path package `mathpkg`
    fs::write(
        lib_dir.join("elang.toml"),
        "[package]\nname = \"mathpkg\"\nversion = \"0.1.0\"\nentry = \"src/lib.el\"\n\n[dependencies]\n",
    )
    .unwrap();
    fs::write(
        lib_dir.join("src/lib.el"),
        "fn int cube(int x)\n    return x * x * x\nend\n\ntest \"lib cube\"\n    assert cube(3) == 27\nend\n",
    )
    .unwrap();

    // Initialize local git package `greeter` to test `--git` + `.elang_pkgs` + `elang.lock`
    let git_repo_dir = tmp_root.join("greeter_git");
    fs::create_dir_all(&git_repo_dir).unwrap();
    fs::write(
        git_repo_dir.join("lib.el"),
        "fn str hello(str who)\n    return \"hi \" + who\nend\n",
    )
    .unwrap();
    assert!(Command::new("git")
        .args(["init"])
        .current_dir(&git_repo_dir)
        .output()
        .unwrap()
        .status
        .success());
    let _ = Command::new("git")
        .args(["config", "user.email", "test@elang.local"])
        .current_dir(&git_repo_dir)
        .output();
    let _ = Command::new("git")
        .args(["config", "user.name", "ELang Test"])
        .current_dir(&git_repo_dir)
        .output();
    assert!(Command::new("git")
        .args(["add", "."])
        .current_dir(&git_repo_dir)
        .output()
        .unwrap()
        .status
        .success());
    assert!(Command::new("git")
        .args(["commit", "-m", "init"])
        .current_dir(&git_repo_dir)
        .output()
        .unwrap()
        .status
        .success());

    let bin = env!("CARGO_BIN_EXE_elang");

    // 2. `elang init` + `elang add` (path and git)
    let init_out = Command::new(bin)
        .args(["init", "myapp"])
        .current_dir(&app_dir)
        .output()
        .unwrap();
    assert!(
        init_out.status.success(),
        "init stderr: {}",
        String::from_utf8_lossy(&init_out.stderr)
    );
    assert!(app_dir.join("elang.toml").is_file());

    let add_path = Command::new(bin)
        .args(["add", "mathpkg", "--path", "../mathpkg"])
        .current_dir(&app_dir)
        .output()
        .unwrap();
    assert!(
        add_path.status.success(),
        "add path stderr: {}",
        String::from_utf8_lossy(&add_path.stderr)
    );

    let git_url = format!("file://{}", git_repo_dir.display());
    let add_git = Command::new(bin)
        .args(["add", "greeter", "--git", &git_url])
        .current_dir(&app_dir)
        .output()
        .unwrap();
    assert!(
        add_git.status.success(),
        "add git stderr: {}",
        String::from_utf8_lossy(&add_git.stderr)
    );
    assert!(app_dir.join("elang.lock").is_file());
    assert!(app_dir.join(".elang_pkgs/greeter/lib.el").is_file());

    // 3. Use packages in `src/main.el` + mix app code with inline `test` blocks
    fs::write(
        app_dir.join("src/main.el"),
        r#"use "mathpkg"
use "greeter"

fn int quad(int x)
    return x * 4
end

test "main inline test"
    assert mathpkg.cube(2) == 8
    assert quad(3) == 12
    assert greeter.hello("dev") == "hi dev"
end

writeln mathpkg.cube(4), " ", greeter.hello("elang")
"#,
    )
    .unwrap();

    // `elang run` with no file arg reads elang.toml entry & skips test blocks!
    let run_out = Command::new(bin)
        .arg("run")
        .current_dir(&app_dir)
        .output()
        .unwrap();
    assert!(
        run_out.status.success(),
        "run stderr: {}",
        String::from_utf8_lossy(&run_out.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&run_out.stdout), "64 hi elang\n");

    // 4. `elang test` discovers & runs all test blocks across src/ and tests/
    let test_out = Command::new(bin)
        .arg("test")
        .current_dir(&app_dir)
        .output()
        .unwrap();
    let test_stdout = String::from_utf8_lossy(&test_out.stdout);
    assert!(
        test_out.status.success(),
        "elang test failed:\nstdout: {}\nstderr: {}",
        test_stdout,
        String::from_utf8_lossy(&test_out.stderr)
    );
    assert!(test_stdout.contains("PASS main inline test"), "{}", test_stdout);
    assert!(test_stdout.contains("PASS basic math"), "{}", test_stdout);

    // 5. Failing assert isolates in child fork & still runs subsequent tests
    let fail_file = app_dir.join("tests/fail_check.el");
    fs::write(
        &fail_file,
        "test \"first pass\"\n    assert 1 == 1\nend\n\ntest \"deliberate fail\"\n    assert 1 == 2, \"bad math\"\nend\n\ntest \"after fail\"\n    assert 2 + 2 == 4\nend\n",
    )
    .unwrap();
    let fail_run = Command::new(bin)
        .args(["test", "tests/fail_check.el"])
        .current_dir(&app_dir)
        .output()
        .unwrap();
    assert!(!fail_run.status.success());
    let fail_stdout = String::from_utf8_lossy(&fail_run.stdout);
    assert!(fail_stdout.contains("PASS first pass"), "{}", fail_stdout);
    assert!(fail_stdout.contains("FAIL deliberate fail"), "{}", fail_stdout);
    assert!(fail_stdout.contains("PASS after fail"), "{}", fail_stdout);
    assert!(fail_stdout.contains("2 passed, 1 failed"), "{}", fail_stdout);

    let _ = fs::remove_dir_all(&tmp_root);
}
