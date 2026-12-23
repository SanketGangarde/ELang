// Benchmark 1: Count primes up to 500,000

fn bool is_prime(int n)
    if n < 2
        return false
    end
    let d = 2
    repeat d * d <= n
        if n % d == 0
            return false
        end
        set d = d + 1
    end
    return true
end

let count = 0
let i = 2
repeat i <= 500000
    if is_prime(i)
        set count = count + 1
    end
    set i = i + 1
end
writeln count
