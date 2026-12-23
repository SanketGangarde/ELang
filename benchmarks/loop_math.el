// Benchmark 2: 100,000,000-iteration integer math loop

let acc = 0
let i = 1
repeat i <= 100000000
    set acc = (acc + i * 3) % 1000000007
    set i = i + 1
end
writeln acc
