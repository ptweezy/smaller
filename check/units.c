/* units.c - how many of an instruction a 64-bit ARM CPU starts per cycle, and how long one takes. A chain of additions gives the clock. */
#include <stdint.h>
#include <stdio.h>
#include <time.h>
#ifdef __APPLE__
#include <pthread.h>
static double now(void) { return (double)clock_gettime_nsec_np(CLOCK_UPTIME_RAW); }
#else
static double now(void) { struct timespec t; clock_gettime(CLOCK_MONOTONIC, &t); return t.tv_sec * 1e9 + t.tv_nsec; }
#endif
#define X8(a) a a a a a a a a
#define X4(a) a a a a
#define CLOB "x0","x1","x2","x3","x4","x5","x6","x7","x8","x9","x10","x11","x12","x13","x14","x15","v0","v1","v2","v3","v4","v5","v6","v7","v16","v17","v18","v19","v20","v21","v22","v23","v24","v25","v26","v27","v28","v29","v30","v31","x30","cc","memory"
static uint8_t buf[4096] __attribute__((aligned(64)));
static double tick;
#define RUN(name, per, body) do { double best = 1e99; for (int r = 0; r < 60; r++) { uint64_t n = 4000; double t = now(); \
	__asm__ volatile("mov x15, %1\n mov x14, %1\n movi v31.2d, #0\n" "1:\n" body "subs %0, %0, #1\n b.ne 1b\n" : "+r"(n) : "r"(buf) : CLOB); \
	t = (now() - t) / 4000; if (t < best) best = t; } if (!tick) { tick = best / per; printf("clock %.2f GHz\n", 1 / tick); } \
	else printf("%-44s %6.2f per cycle, %5.2f cycles each\n", name, per * tick / best, best / tick / per); } while (0)
int main(void)
{
#ifdef __APPLE__
	pthread_set_qos_class_self_np(QOS_CLASS_USER_INTERACTIVE, 0);
#endif
	double t = now(); while (now() - t < 2e8) ;
	RUN("", 64, X8(X8("add x0, x0, #1\n")));
	RUN("add (independent)", 64, X8("add x0, x15, #1\n add x1, x15, #1\n add x2, x15, #1\n add x3, x15, #1\n add x4, x15, #1\n add x5, x15, #1\n add x6, x15, #1\n add x7, x15, #1\n"));
	RUN("lsl by register", 64, X8("lsl x0, x15, x14\n lsl x1, x15, x14\n lsl x2, x15, x14\n lsl x3, x15, x14\n lsl x4, x15, x14\n lsl x5, x15, x14\n lsl x6, x15, x14\n lsl x7, x15, x14\n"));
	RUN("csel", 64, X8("csel x0, x15, x14, eq\n csel x1, x15, x14, eq\n csel x2, x15, x14, eq\n csel x3, x15, x14, eq\n csel x4, x15, x14, eq\n csel x5, x15, x14, eq\n csel x6, x15, x14, eq\n csel x7, x15, x14, eq\n"));
	RUN("crc32x (chain)", 64, X8(X8("crc32x w0, w0, x15\n")));
	RUN("crc32x (independent)", 64, X8("crc32x w0, wzr, x15\n crc32x w1, wzr, x15\n crc32x w2, wzr, x15\n crc32x w3, wzr, x15\n crc32x w4, wzr, x15\n crc32x w5, wzr, x15\n crc32x w6, wzr, x15\n crc32x w7, wzr, x15\n"));
	RUN("crc32x with one fmov to a vector for each 8", 72, X8("crc32x w0, wzr, x15\n crc32x w1, wzr, x15\n crc32x w2, wzr, x15\n crc32x w3, wzr, x15\n crc32x w4, wzr, x15\n crc32x w5, wzr, x15\n crc32x w6, wzr, x15\n crc32x w7, wzr, x15\n fmov d0, x7\n"));
	RUN("fmov to a vector", 64, X8("fmov d0, x15\n fmov d1, x15\n fmov d2, x15\n fmov d3, x15\n fmov d4, x15\n fmov d5, x15\n fmov d6, x15\n fmov d7, x15\n"));
	RUN("fmov from a vector", 64, X8("fmov x0, d31\n fmov x1, d31\n fmov x2, d31\n fmov x3, d31\n fmov x4, d31\n fmov x5, d31\n fmov x6, d31\n fmov x7, d31\n"));
	RUN("mov from the upper lane", 64, X8("mov x0, v31.d[1]\n mov x1, v31.d[1]\n mov x2, v31.d[1]\n mov x3, v31.d[1]\n mov x4, v31.d[1]\n mov x5, v31.d[1]\n mov x6, v31.d[1]\n mov x7, v31.d[1]\n"));
	RUN("fmov there and back (chain, both together)", 32, X8(X4("fmov d0, x0\n fmov x0, d0\n")));
	RUN("eor (chain)", 64, X8(X8("eor v0.16b, v0.16b, v31.16b\n")));
	RUN("eor", 64, X8("eor v0.16b, v31.16b, v30.16b\n eor v1.16b, v31.16b, v30.16b\n eor v2.16b, v31.16b, v30.16b\n eor v3.16b, v31.16b, v30.16b\n eor v4.16b, v31.16b, v30.16b\n eor v5.16b, v31.16b, v30.16b\n eor v6.16b, v31.16b, v30.16b\n eor v7.16b, v31.16b, v30.16b\n"));
	RUN("pmull (chain)", 64, X8(X8("pmull v0.1q, v0.1d, v31.1d\n")));
	RUN("pmull", 64, X8("pmull v0.1q, v31.1d, v30.1d\n pmull v1.1q, v31.1d, v30.1d\n pmull v2.1q, v31.1d, v30.1d\n pmull v3.1q, v31.1d, v30.1d\n pmull v4.1q, v31.1d, v30.1d\n pmull v5.1q, v31.1d, v30.1d\n pmull v6.1q, v31.1d, v30.1d\n pmull v7.1q, v31.1d, v30.1d\n"));
#define P(d, a, b) "pmull v" d ".1q, v" a ".1d, v" b ".1d\n"
#define E(d, a, b) "eor v" d ".16b, v" a ".16b, v" b ".16b\n"
#define PE(d) P(d, "31", "30") E(d, d, "29")
	RUN("pmull and eor to the same register (pairs)", 64, X8(PE("0") PE("1") PE("2") PE("3") PE("4") PE("5") PE("6") PE("7")));
	RUN("pmull and eor, chain through the eor (pairs)", 64, X8(X4(P("0", "31", "30") E("0", "0", "1") P("1", "31", "30") E("1", "1", "0"))));
	RUN("pmull and eor to another register, chain", 64, X8(X8(P("0", "31", "30") E("1", "1", "0"))));
	RUN("pmull and eor, chain through the pmull", 64, X8(X8(P("0", "0", "30") E("0", "0", "29"))));
#ifndef NO_SHA3
#ifdef __APPLE__
#define ARCH ""
#else
#define ARCH ".arch armv8.2-a+crypto+crc+sha3\n"
#endif
	RUN("eor3", 64, ARCH X8("eor3 v0.16b, v31.16b, v30.16b, v29.16b\n eor3 v1.16b, v31.16b, v30.16b, v29.16b\n eor3 v2.16b, v31.16b, v30.16b, v29.16b\n eor3 v3.16b, v31.16b, v30.16b, v29.16b\n eor3 v4.16b, v31.16b, v30.16b, v29.16b\n eor3 v5.16b, v31.16b, v30.16b, v29.16b\n eor3 v6.16b, v31.16b, v30.16b, v29.16b\n eor3 v7.16b, v31.16b, v30.16b, v29.16b\n"));
	RUN("eor3 (chain)", 64, ARCH X8(X8("eor3 v0.16b, v0.16b, v30.16b, v29.16b\n")));
	RUN("two pmull and an eor3 (threes)", 32, ARCH X8(X4(P("0", "31", "30") P("1", "31", "30") "eor3 v2.16b, v29.16b, v0.16b, v1.16b\n")));
#endif
	RUN("tbl", 64, X8("tbl v0.16b, {v31.16b}, v30.16b\n tbl v1.16b, {v31.16b}, v30.16b\n tbl v2.16b, {v31.16b}, v30.16b\n tbl v3.16b, {v31.16b}, v30.16b\n tbl v4.16b, {v31.16b}, v30.16b\n tbl v5.16b, {v31.16b}, v30.16b\n tbl v6.16b, {v31.16b}, v30.16b\n tbl v7.16b, {v31.16b}, v30.16b\n"));
	RUN("dup from a lane", 64, X8("dup v0.2d, v31.d[1]\n dup v1.2d, v31.d[1]\n dup v2.2d, v31.d[1]\n dup v3.2d, v31.d[1]\n dup v4.2d, v31.d[1]\n dup v5.2d, v31.d[1]\n dup v6.2d, v31.d[1]\n dup v7.2d, v31.d[1]\n"));
	RUN("ldr x", 64, X8("ldr x0, [x15]\n ldr x1, [x15, #8]\n ldr x2, [x15, #16]\n ldr x3, [x15, #24]\n ldr x4, [x15, #32]\n ldr x5, [x15, #40]\n ldr x6, [x15, #48]\n ldr x7, [x15, #56]\n"));
	RUN("ldp x, x", 32, X8("ldp x0, x1, [x15]\n ldp x2, x3, [x15, #16]\n ldp x4, x5, [x15, #32]\n ldp x6, x7, [x15, #48]\n"));
	RUN("ldr q", 64, X8("ldr q0, [x15]\n ldr q1, [x15, #16]\n ldr q2, [x15, #32]\n ldr q3, [x15, #48]\n ldr q4, [x15, #64]\n ldr q5, [x15, #80]\n ldr q6, [x15, #96]\n ldr q7, [x15, #112]\n"));
	RUN("ldp q, q", 32, X8("ldp q0, q1, [x15]\n ldp q2, q3, [x15, #32]\n ldp q4, q5, [x15, #64]\n ldp q6, q7, [x15, #96]\n"));
	RUN("ldp q, q (not aligned)", 32, X8("ldp q0, q1, [x15, #16]\n ldp q2, q3, [x15, #48]\n ldp q4, q5, [x15, #80]\n ldp q6, q7, [x15, #112]\n"));
	RUN("ld1r", 64, X8("ld1r {v0.2d}, [x15]\n ld1r {v1.2d}, [x15]\n ld1r {v2.2d}, [x15]\n ld1r {v3.2d}, [x15]\n ld1r {v4.2d}, [x15]\n ld1r {v5.2d}, [x15]\n ld1r {v6.2d}, [x15]\n ld1r {v7.2d}, [x15]\n"));
	RUN("taken branches", 64, X8(X8("b 2f\n 2:\n")));
	RUN("taken branches, one instruction between", 64, X8(X8("b 2f\n nop\n 2: add x0, x15, #1\n")));
	RUN("calls (bl and ret, pairs)", 32, "b 4f\n 3: ret\n 4:\n" X8(X4("bl 3b\n")) );
	RUN("nop", 64, X8(X8("nop\n")));
	return 0;
}
