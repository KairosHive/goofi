/* r6/D: C code of a dependency, for the Windows and macOS probes. It includes no header, so it
   compiles with the bundled compiler alone (no C library headers of any vendor). A 16 KiB local
   buffer makes the compiler emit the stack probe (`__chkstk` on Windows); the copy into it is a
   `memcpy`. Both are names the loader binds for any node. */
void *memcpy(void *dst, const void *src, __SIZE_TYPE__ n);

unsigned int r6d_crc32(const unsigned char *p, __SIZE_TYPE__ n) {
    unsigned int table[256];
    unsigned char chunk[16384];
    for (unsigned int i = 0; i < 256; i++) {
        unsigned int c = i;
        for (int k = 0; k < 8; k++) c = (c & 1) ? 0xEDB88320u ^ (c >> 1) : c >> 1;
        table[i] = c;
    }
    unsigned int crc = 0xFFFFFFFFu;
    while (n) {
        __SIZE_TYPE__ m = n < sizeof chunk ? n : sizeof chunk;
        memcpy(chunk, p, m);
        for (__SIZE_TYPE__ i = 0; i < m; i++) crc = table[(crc ^ chunk[i]) & 0xFF] ^ (crc >> 8);
        p += m;
        n -= m;
    }
    return crc ^ 0xFFFFFFFFu;
}

/* A one-pole low-pass filter in place; answers the sum of the output. */
double r6d_lowpass(float *x, __SIZE_TYPE__ n, float a) {
    float y = 0.0f;
    double sum = 0.0;
    for (__SIZE_TYPE__ i = 0; i < n; i++) {
        y += a * (x[i] - y);
        x[i] = y;
        sum += y;
    }
    return sum;
}
