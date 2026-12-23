def is_prime(n: int) -> bool:
    if n < 2:
        return False
    d = 2
    while d * d <= n:
        if n % d == 0:
            return False
        d += 1
    return True

count = 0
i = 2
while i <= 500000:
    if is_prime(i):
        count += 1
    i += 1
print(count)
