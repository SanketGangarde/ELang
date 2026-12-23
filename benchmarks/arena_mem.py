total = 0
for _ in range(10):
    items = []
    for i in range(100000):
        buf = bytearray(64)
        buf[0] = i % 250
        total += buf[0]
        items.append(buf)
print(total)
