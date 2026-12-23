// Benchmark 3b: Reusable sized arena (6.4 MB once + reset)

let total = 0
arena scratch(6400000)
    let round = 0
    repeat round < 10
        let i = 0
        repeat i < 100000
            let buf = scratch.bytes(64)
            set buf[0] = (i % 250) as u8
            set total = total + (buf[0] as int)
            set i = i + 1
        end
        scratch.reset()
        set round = round + 1
    end
end
say total
writeln total
