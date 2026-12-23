acc = 0
i = 1
while i <= 100000000:
    acc = (acc + i * 3) % 1000000007
    i += 1
print(acc)
