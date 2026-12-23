// Benchmark 3: 1,000,000 safe 64-byte allocations (10 rounds x 100,000)

let total = 0
let round = 0
repeat round < 10
    arena scratch
        let i = 0
        repeat i < 100000
            let buf = scratch.bytes(64)
            set buf[0] = (i % 250) as u8
            set total = total + (buf[0] as int)
            set i = i + 1
        end
    end
    set round = round + 1
end
writeln total
