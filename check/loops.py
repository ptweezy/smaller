"""loops.py > loops.c - loops for a CRC-32 on 64-bit ARM that take S words with CRC32X and fold V chunks per round, to see which shape a CPU runs fastest. How the state of the words goes over to the chunks: a = FMOV and an XOR after folding, b = FMOV and an XOR before it, m = through memory, i = inserted into the loaded chunk, n = not at all; 3 = with EOR3"""
shapes = [(8, 4, 'a'), (8, 4, 'm'), (8, 4, 'n'), (10, 4, 'a'), (10, 4, 'm'), (12, 4, 'a'), (12, 4, 'm'), (14, 4, 'a'), (16, 4, 'a'), (16, 4, 'b'), (16, 4, 'm'), (16, 4, 'n'), (12, 5, 'a'), (12, 6, 'a'), (16, 5, 'a'), (16, 6, 'a'), (16, 8, 'a'), (12, 3, 'a'), (16, 0, 'n'), (24, 4, 'a'), (8, 4, 'a3'), (12, 4, 'a3'), (16, 4, 'a3')]
print('''#include <arm_acle.h>
#include <arm_neon.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <time.h>
static double now(void) { struct timespec t; clock_gettime(CLOCK_MONOTONIC, &t); return t.tv_sec * 1e9 + t.tv_nsec; }
static inline uint64_t w8(const uint8_t *p) { uint64_t x; memcpy(&x, p, 8); return x; }
static uint8_t buf[(1 << 20) + 4096] __attribute__((aligned(64)));
#define LO(x) vreinterpretq_u8_p128(vmull_p64(vgetq_lane_p64(vreinterpretq_p64_u8(x), 0), k0))
#define HI(x) vreinterpretq_u8_p128(vmull_high_p64(vreinterpretq_p64_u8(x), k))
static inline uint8x16_t low(uint64_t s) { uint8x16_t v; __asm__("fmov %d0, %1" : "=w"(v) : "r"(s)); return v; }
#define KEEP(x) __asm__("" : "+w"(x))
''')
for S, V, m in shapes:
    n = 8 * S + 16 * V
    print(f'static uint32_t f{S}_{V}_{m}(const uint8_t *p, const uint8_t *e) {{\n\tpoly64x2_t k = vreinterpretq_p64_u64(vdupq_n_u64(0x1234567)); __asm__("" : "+w"(k)); poly64_t k0 = vgetq_lane_p64(k, 0); uint32_t s = 0; (void)k0;')
    for i in range(V): print(f'\tuint8x16_t x{i} = vld1q_u8(p + {16*i});')
    print(f'\tfor (; p < e; p += {n}) {{\n\t\ts = 0;' + ''.join(f' s = __crc32d(s, w8(p + {8*i}));' for i in range(S)))
    print('\t\t' + ' '.join(f'uint8x16_t c{i} = vld1q_u8(p + {8*S+16*i});' for i in range(V)))
    low = 'low(s)'
    if V and m[0] == 'b': print(f'\t\tc0 = veorq_u8(c0, {low}); KEEP(c0);')
    if V and m[0] == 'i': print('\t\tuint32_t z = s ^ (uint32_t)*(const uint32_t *)(p + %d); c0 = vreinterpretq_u8_u32(vsetq_lane_u32(z, vreinterpretq_u32_u8(c0), 0)); KEEP(c0);' % (8*S))
    for i in range(V):
        if '3' in m: print(f'\t\tx{i} = veor3q_u8(LO(x{i}), HI(x{i}), c{i});')
        else: print(f'\t\t{{ uint8x16_t a = LO(x{i}), b = HI(x{i}); a = veorq_u8(a, b); KEEP(a); x{i} = veorq_u8(a, c{i}); }}')
    if V and m[0] == 'a': print(f'\t\tx0 = veorq_u8(x0, {low});')
    if V and m[0] == 'm': print('\t\tvolatile uint32_t t = s; x0 = veorq_u8(x0, vreinterpretq_u8_u32(vld1q_lane_u32((const uint32_t *)&t, vdupq_n_u32(0), 0)));')
    if V: print('\t\t' + ' '.join(f'KEEP(x{i});' for i in range(V)))
    if not V or m[0] == 'n': print('\t\t__asm__ volatile("" : : "r"(s));')
    print('\t}')
    if V: print('\tuint8x16_t t = x0;' + ''.join(f' t = veorq_u8(t, x{i});' for i in range(1, V)) + ' s ^= vaddvq_u8(t);')
    print('\treturn s;\n}')
print('''int main(void) {
	for (size_t i = 0; i < sizeof buf; i++) buf[i] = i * 7;
	double tick = 1e99; for (int r = 0; r < 200; r++) { uint64_t n = 4000, x = 0; double t = now(); __asm__ volatile("1: add %1, %1, #1\\n add %1, %1, #1\\n add %1, %1, #1\\n add %1, %1, #1\\n add %1, %1, #1\\n add %1, %1, #1\\n add %1, %1, #1\\n add %1, %1, #1\\n subs %0, %0, #1\\n b.ne 1b" : "+r"(n), "+r"(x) : : "cc"); t = (now() - t) / 32000; if (t < tick) tick = t; }
	printf("loops: clock %.2f GHz; bytes per cycle for 4 KB, 32 KB, 1 MB, and cycles per round (32 KB)\\n", 1 / tick);
	struct { const char *name; uint32_t (*f)(const uint8_t *, const uint8_t *); int n; } t[] = {''')
for S, V, m in shapes: print(f'\t\t{{"{S}_{V}_{m}", f{S}_{V}_{m}, {8*S+16*V}}},')
print('''	};
	size_t sizes[3] = {4096, 32768, 1 << 20}; volatile uint32_t sink = 0;
	for (size_t i = 0; i < sizeof t / sizeof *t; i++) {
		double g[3], c = 0;
		for (int j = 0; j < 3; j++) {
			size_t n = sizes[j] / t[i].n * t[i].n; double best = 1e99; int reps = (int)(262144 / n) + 1;
			for (int r = 0; r < (j < 2 ? 60 : 30); r++) { double a = now(); for (int q = 0; q < reps; q++) sink += t[i].f(buf, buf + n); a = (now() - a) / reps; if (a < best) best = a; }
			g[j] = n / (best / tick); if (j == 1) c = best / tick / (n / t[i].n);
		}
		printf("loops: %-8s %3d bytes %6.2f %6.2f %6.2f   %6.2f\\n", t[i].name, t[i].n, g[0], g[1], g[2], c);
	}
}''')
