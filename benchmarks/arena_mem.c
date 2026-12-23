#include <stdio.h>
#include <stdlib.h>
#include <stdint.h>

int main(void) {
    int64_t total = 0;
    uint8_t** ptrs = (uint8_t**)malloc(100000 * sizeof(uint8_t*));
    for (int64_t round = 0; round < 10; round++) {
        for (int64_t i = 0; i < 100000; i++) {
            uint8_t* buf = (uint8_t*)calloc(64, 1);
            buf[0] = (uint8_t)(i % 250);
            total += (int64_t)buf[0];
            ptrs[i] = buf;
        }
        for (int64_t i = 0; i < 100000; i++) {
            free(ptrs[i]);
        }
    }
    free(ptrs);
    printf("%lld\n", (long long)total);
    return 0;
}
