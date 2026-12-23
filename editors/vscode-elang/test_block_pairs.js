const assert = require("assert");
const { findBlockPairs } = require("./extension");

// 1. Nested functions: outer fn..end on level 0, inner fn..end on level 1
const nestedFns = `
fn int outer(int x)
    fn int inner(int y)
        return y + 1
    end
    return inner(x)
end
`;
const r1 = findBlockPairs(nestedFns);
assert.strictEqual(r1.unmatched.length, 0);
assert.strictEqual(
  r1.buckets[0].length,
  2,
  "outer fn and outer end share level 0",
);
assert.strictEqual(r1.buckets[0][0].startLine, 1);
assert.strictEqual(r1.buckets[0][1].startLine, 6);
assert.strictEqual(
  r1.buckets[1].length,
  2,
  "inner fn and inner end share level 1",
);
assert.strictEqual(r1.buckets[1][0].startLine, 2);
assert.strictEqual(r1.buckets[1][1].startLine, 4);

// 2. extern fn has no end, strings/comments/fields ignored, else matches if..end
const mixed = `
extern fn i32 getpid()
// fn fake comment end
fn demo(str s)
    let text = "fn inner end"
    if s.len() > 0
        writeln "ok"
    else
        writeln "empty"
    end
end
`;
const r2 = findBlockPairs(mixed);
assert.strictEqual(r2.unmatched.length, 0);
assert.strictEqual(
  r2.buckets[0].length,
  2,
  "fn demo and final end share level 0",
);
assert.strictEqual(r2.buckets[0][0].startLine, 3);
assert.strictEqual(r2.buckets[0][1].startLine, 10);
assert.strictEqual(
  r2.buckets[1].length,
  3,
  "if, else, and inner end share level 1",
);
const b1Lines = r2.buckets[1].map((x) => x.startLine).sort((a, b) => a - b);
assert.deepStrictEqual(
  b1Lines,
  [5, 7, 9],
  "if, else, and inner end share level 1",
);

// 3. Unmatched end is flagged
const broken = `
fn broken()
    writeln "hi"
`;
const r3 = findBlockPairs(broken);
assert.strictEqual(r3.unmatched.length, 1);
assert.strictEqual(r3.unmatched[0].startLine, 1);

// 4. enum..end and match..case..else..end block pairing
const enumMatch = `
enum Shape
    Circle(f64 r)
    None
end

fn describe(Shape s)
    match s
        case Shape.Circle(r)
            writeln r
        else
            writeln "none"
    end
end
`;
const r4 = findBlockPairs(enumMatch);
assert.strictEqual(r4.unmatched.length, 0);
assert.strictEqual(
  r4.buckets[0].length,
  4,
  "enum..end and fn..end share level 0",
);
assert.strictEqual(
  r4.buckets[1].length,
  4,
  "match, case, else, and end share level 1",
);

// 5. trait..end and struct with nested fn..end methods
const traitStruct = `
trait Greeter
    fn greet(self)
end

struct User with Greeter
    str name
    fn greet(self)
        writeln self.name
    end
end
`;
const r5 = findBlockPairs(traitStruct);
assert.strictEqual(r5.unmatched.length, 0);
assert.strictEqual(
  r5.buckets[0].length,
  4,
  "trait..end and struct..end share level 0",
);

// 6. async fn..end, fn(...) field types without end, and single/multi-line lambdas
const asyncAndClosures = `
struct Button
    fn(int) -> int cb
end

async fn int compute(int x)
    let double = (int y) => y * 2
    let calc = (int y) =>
        return double(y) + x
    end
    return calc(x)
end
`;
const r6 = findBlockPairs(asyncAndClosures);
assert.strictEqual(r6.unmatched.length, 0);
assert.strictEqual(r6.buckets[0].length, 4, "struct..end and async fn..end match on level 0");
assert.strictEqual(r6.buckets[1].length, 2, "multi-line =>..end matches on level 1");

// 7. test "..." ... end blocks pair on level 0
const testBlock = `
test "adds"
    assert 1 + 1 == 2
end
`;
const r7 = findBlockPairs(testBlock);
assert.strictEqual(r7.unmatched.length, 0);
assert.strictEqual(r7.buckets[0].length, 2, "test..end matches on level 0");

assert.strictEqual(
  r5.buckets[1].length,
  2,
  "method fn..end inside struct shares level 1",
);

console.log("All block-pair colorizer tests passed!");
