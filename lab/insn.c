/* Throughput (cycles per instruction, 8 independent copies) and latency (one
 * dependent chain) of the instructions the design leans on. */
#include "cyc.h"
#include <stdio.h>
#include <string.h>
static uint8_t mem[65536 + 4096] __attribute__((aligned(4096)));
static double G;
#define RUN(name, n, setup, body, ...) do { double best = 1e30; for (int r = 0; r < 7; r++) { uint64_t c = 200000; double t = ns_now(); __asm__ volatile(setup "\n1:\n" body "\n dec %0\n jnz 1b\n vzeroupper" : "+r"(c) : "r"(mem) : "rax", "rbx", "rcx", "rdx", "rsi", "rdi", "r8", "r9", "r10", "r11", "memory", "cc", "xmm0","xmm1","xmm2","xmm3","xmm4","xmm5","xmm6","xmm7","xmm8","xmm9","xmm10","xmm11","xmm12","xmm13","xmm14","xmm15" __VA_ARGS__); t = ns_now() - t; if (t < best) best = t; } printf("%-44s %6.2f\n", name, best * G / 200000 / (n)); } while (0)
#define R8(a) a(0) a(1) a(2) a(3) a(4) a(5) a(6) a(7)
#define STR_(x) #x
#define S(x) STR_(x)
int main(void) {
	G = core_ghz(); printf("%.2f GHz, cycles per instruction\n", G); memset(mem, 0, sizeof mem);
#define Z(i) "%%ymm" #i
	RUN("scalar load, tput", 8, "", "mov (%1),%%rax\n mov 8(%1),%%rbx\n mov 4112(%1),%%rcx\n mov 4120(%1),%%rdx\n mov 4128(%1),%%rsi\n mov 4136(%1),%%rdi\n mov 4144(%1),%%r8\n mov 4152(%1),%%r9");
	RUN("load latency (pointer chain)", 1, "xor %%eax,%%eax", "mov (%1,%%rax),%%rax");
	RUN("shrx tput", 8, "", "shrx %%rax,%%rbx,%%rcx\n shrx %%rax,%%rbx,%%rdx\n shrx %%rax,%%rbx,%%rsi\n shrx %%rax,%%rbx,%%rdi\n shrx %%rax,%%rbx,%%r8\n shrx %%rax,%%rbx,%%r9\n shrx %%rax,%%rbx,%%r10\n shrx %%rax,%%rbx,%%r11");
	RUN("bzhi tput", 8, "", "bzhi %%rax,%%rbx,%%rcx\n bzhi %%rax,%%rbx,%%rdx\n bzhi %%rax,%%rbx,%%rsi\n bzhi %%rax,%%rbx,%%rdi\n bzhi %%rax,%%rbx,%%r8\n bzhi %%rax,%%rbx,%%r9\n bzhi %%rax,%%rbx,%%r10\n bzhi %%rax,%%rbx,%%r11");
	RUN("bzhi lat", 1, "mov $64,%%eax", "bzhi %%rax,%%rbx,%%rbx");
	RUN("pext tput", 8, "", "pext %%rax,%%rbx,%%rcx\n pext %%rax,%%rbx,%%rdx\n pext %%rax,%%rbx,%%rsi\n pext %%rax,%%rbx,%%rdi\n pext %%rax,%%rbx,%%r8\n pext %%rax,%%rbx,%%r9\n pext %%rax,%%rbx,%%r10\n pext %%rax,%%rbx,%%r11");
	RUN("8-byte store, same line, tput", 8, "", "mov %%rax,(%1)\n mov %%rax,8(%1)\n mov %%rax,16(%1)\n mov %%rax,24(%1)\n mov %%rax,32(%1)\n mov %%rax,40(%1)\n mov %%rax,48(%1)\n mov %%rax,56(%1)");
	RUN("32-byte store, aligned, 4 KiB apart lines", 4, "", "vmovdqu %%ymm0,(%1)\n vmovdqu %%ymm0,64(%1)\n vmovdqu %%ymm0,128(%1)\n vmovdqu %%ymm0,192(%1)");
	RUN("32-byte store, crossing a line", 4, "", "vmovdqu %%ymm0,48(%1)\n vmovdqu %%ymm0,176(%1)\n vmovdqu %%ymm0,304(%1)\n vmovdqu %%ymm0,432(%1)");
	RUN("32-byte load, crossing a line", 4, "", "vmovdqu 48(%1),%%ymm0\n vmovdqu 176(%1),%%ymm1\n vmovdqu 304(%1),%%ymm2\n vmovdqu 432(%1),%%ymm3");
	RUN("store 32 then load 32 inside it, lat", 1, "", "vmovdqu %%ymm0,(%1)\n vmovdqu (%1),%%ymm0");
	RUN("store 32, load 32 at +8 (2 stores), lat", 1, "", "vmovdqu %%ymm0,(%1)\n vmovdqu %%ymm0,32(%1)\n vmovdqu 8(%1),%%ymm0");
	RUN("vpgatherdd ymm (8 x 4 bytes)", 2, "vpxor %%ymm7,%%ymm7,%%ymm7", "vpcmpeqd %%ymm1,%%ymm1,%%ymm1\n vpgatherdd %%ymm1,(%1,%%ymm7,4),%%ymm0\n vpcmpeqd %%ymm2,%%ymm2,%%ymm2\n vpgatherdd %%ymm2,(%1,%%ymm7,4),%%ymm3");
	RUN("vpgatherqq ymm (4 x 8 bytes)", 2, "vpxor %%ymm7,%%ymm7,%%ymm7", "vpcmpeqd %%ymm1,%%ymm1,%%ymm1\n vpgatherqq %%ymm1,(%1,%%ymm7,1),%%ymm0\n vpcmpeqd %%ymm2,%%ymm2,%%ymm2\n vpgatherqq %%ymm2,(%1,%%ymm7,1),%%ymm3");
	RUN("vpgatherqq ymm latency", 1, "vpxor %%ymm7,%%ymm7,%%ymm7\n vpxor %%ymm0,%%ymm0,%%ymm0", "vpcmpeqd %%ymm1,%%ymm1,%%ymm1\n vpgatherqq %%ymm1,(%1,%%ymm0,1),%%ymm3\n vmovdqa %%ymm3,%%ymm0");
	RUN("vpshufb ymm tput", 8, "", "vpshufb %%ymm0,%%ymm0,%%ymm1\n vpshufb %%ymm0,%%ymm0,%%ymm2\n vpshufb %%ymm0,%%ymm0,%%ymm3\n vpshufb %%ymm0,%%ymm0,%%ymm4\n vpshufb %%ymm0,%%ymm0,%%ymm5\n vpshufb %%ymm0,%%ymm0,%%ymm6\n vpshufb %%ymm0,%%ymm0,%%ymm7\n vpshufb %%ymm0,%%ymm0,%%ymm8");
	RUN("vpsrlvq ymm tput", 8, "", "vpsrlvq %%ymm0,%%ymm0,%%ymm1\n vpsrlvq %%ymm0,%%ymm0,%%ymm2\n vpsrlvq %%ymm0,%%ymm0,%%ymm3\n vpsrlvq %%ymm0,%%ymm0,%%ymm4\n vpsrlvq %%ymm0,%%ymm0,%%ymm5\n vpsrlvq %%ymm0,%%ymm0,%%ymm6\n vpsrlvq %%ymm0,%%ymm0,%%ymm7\n vpsrlvq %%ymm0,%%ymm0,%%ymm8");
	RUN("vmovq gpr->xmm + vpinsrq", 2, "", "vmovq %%rax,%%xmm0\n vpinsrq $1,%%rbx,%%xmm0,%%xmm0\n vmovq %%rcx,%%xmm1\n vpinsrq $1,%%rdx,%%xmm1,%%xmm1");
	if (__builtin_cpu_supports("avx512vbmi2")) {
#define T8(op) op "%%zmm0,%%zmm0,%%zmm1\n" op "%%zmm0,%%zmm0,%%zmm2\n" op "%%zmm0,%%zmm0,%%zmm3\n" op "%%zmm0,%%zmm0,%%zmm4\n" op "%%zmm0,%%zmm0,%%zmm5\n" op "%%zmm0,%%zmm0,%%zmm6\n" op "%%zmm0,%%zmm0,%%zmm7\n" op "%%zmm0,%%zmm0,%%zmm8"
		RUN("vpermb zmm tput", 8, "", T8("vpermb ")); RUN("vpermb zmm lat", 1, "", "vpermb %%zmm0,%%zmm0,%%zmm0");
		RUN("vpermi2b zmm tput", 8, "", T8("vpermi2b ")); RUN("vpermi2b zmm lat", 1, "", "vpermi2b %%zmm0,%%zmm0,%%zmm0");
		RUN("vpermt2w zmm tput", 8, "", T8("vpermt2w ")); RUN("vpermi2d zmm tput", 8, "", T8("vpermi2d "));
		RUN("vpmultishiftqb zmm tput", 8, "", T8("vpmultishiftqb ")); RUN("vpsrlvw zmm tput", 8, "", T8("vpsrlvw ")); RUN("vpsrlvq zmm tput", 8, "", T8("vpsrlvq "));
		RUN("vpshldvq zmm tput", 8, "", T8("vpshldvq ")); RUN("vpaddd zmm tput", 8, "", T8("vpaddd ")); RUN("vpmaddubsw zmm tput", 8, "", T8("vpmaddubsw "));
		RUN("vpcompressb zmm reg tput", 4, "kxnorq %%k1,%%k1,%%k1", "vpcompressb %%zmm0,%%zmm1%{%%k1%}%{z%}\n vpcompressb %%zmm0,%%zmm2%{%%k1%}%{z%}\n vpcompressb %%zmm0,%%zmm3%{%%k1%}%{z%}\n vpcompressb %%zmm0,%%zmm4%{%%k1%}%{z%}");
		RUN("vpcompressd zmm reg tput", 4, "kxnorq %%k1,%%k1,%%k1", "vpcompressd %%zmm0,%%zmm1%{%%k1%}%{z%}\n vpcompressd %%zmm0,%%zmm2%{%%k1%}%{z%}\n vpcompressd %%zmm0,%%zmm3%{%%k1%}%{z%}\n vpcompressd %%zmm0,%%zmm4%{%%k1%}%{z%}");
		RUN("vpexpandb zmm reg tput", 4, "kxnorq %%k1,%%k1,%%k1", "vpexpandb %%zmm0,%%zmm1%{%%k1%}%{z%}\n vpexpandb %%zmm0,%%zmm2%{%%k1%}%{z%}\n vpexpandb %%zmm0,%%zmm3%{%%k1%}%{z%}\n vpexpandb %%zmm0,%%zmm4%{%%k1%}%{z%}");
		RUN("vpcmpub zmm -> k tput", 4, "", "vpcmpub $1,%%zmm0,%%zmm0,%%k1\n vpcmpub $1,%%zmm0,%%zmm0,%%k2\n vpcmpub $1,%%zmm0,%%zmm0,%%k3\n vpcmpub $1,%%zmm0,%%zmm0,%%k4");
		RUN("kmovq r->k tput", 4, "", "kmovq %%rax,%%k1\n kmovq %%rax,%%k2\n kmovq %%rax,%%k3\n kmovq %%rax,%%k4"); RUN("kmovq k->r tput", 4, "", "kmovq %%k1,%%rax\n kmovq %%k1,%%rbx\n kmovq %%k1,%%rcx\n kmovq %%k1,%%rdx");
		RUN("vpgatherqq zmm (8 x 8 bytes)", 2, "vpxorq %%zmm7,%%zmm7,%%zmm7", "kxnorw %%k1,%%k1,%%k1\n vpgatherqq (%1,%%zmm7,1),%%zmm0%{%%k1%}\n kxnorw %%k2,%%k2,%%k2\n vpgatherqq (%1,%%zmm7,1),%%zmm3%{%%k2%}");
		RUN("vpgatherdd zmm (16 x 4 bytes)", 2, "vpxorq %%zmm7,%%zmm7,%%zmm7", "kxnorw %%k1,%%k1,%%k1\n vpgatherdd (%1,%%zmm7,1),%%zmm0%{%%k1%}\n kxnorw %%k2,%%k2,%%k2\n vpgatherdd (%1,%%zmm7,1),%%zmm3%{%%k2%}");
		RUN("vpgatherqq zmm, mask copied from k7, same addr", 2, "vpxorq %%zmm7,%%zmm7,%%zmm7\n kxnorq %%k7,%%k7,%%k7", "kmovq %%k7,%%k1\n vpxor %%xmm0,%%xmm0,%%xmm0\n vpgatherqq (%1,%%zmm7,1),%%zmm0%{%%k1%}\n kmovq %%k7,%%k2\n vpxor %%xmm3,%%xmm3,%%xmm3\n vpgatherqq (%1,%%zmm7,1),%%zmm3%{%%k2%}");
		for (int i = 0; i < 8; i++) ((uint64_t *)mem)[4096 + i] = (uint64_t)i * 712;
		RUN("vpgatherqq zmm, mask from k7, 8 lines", 2, "vmovdqu64 32768(%1),%%zmm7\n kxnorq %%k7,%%k7,%%k7", "kmovq %%k7,%%k1\n vpxor %%xmm0,%%xmm0,%%xmm0\n vpgatherqq (%1,%%zmm7,1),%%zmm0%{%%k1%}\n kmovq %%k7,%%k2\n vpxor %%xmm3,%%xmm3,%%xmm3\n vpgatherqq (%1,%%zmm7,1),%%zmm3%{%%k2%}");
		RUN("vpgatherdd zmm, mask from k7, 16 lines", 2, "vmovdqu64 32768(%1),%%ymm7\n vpmovqd %%zmm7,%%ymm7\n vinserti64x4 $1,%%ymm7,%%zmm7,%%zmm7\n kxnorq %%k7,%%k7,%%k7", "kmovq %%k7,%%k1\n vpxor %%xmm0,%%xmm0,%%xmm0\n vpgatherdd (%1,%%zmm7,1),%%zmm0%{%%k1%}\n kmovq %%k7,%%k2\n vpxor %%xmm3,%%xmm3,%%xmm3\n vpgatherdd (%1,%%zmm7,1),%%zmm3%{%%k2%}");
		RUN("vpgatherqq zmm latency, mask from k7", 1, "vpxorq %%zmm0,%%zmm0,%%zmm0\n kxnorq %%k7,%%k7,%%k7", "kmovq %%k7,%%k1\n vpxor %%xmm3,%%xmm3,%%xmm3\n vpgatherqq (%1,%%zmm0,1),%%zmm3%{%%k1%}\n vmovdqa64 %%zmm3,%%zmm0");
		RUN("kxnorq k1,k1,k1 chain", 1, "", "kxnorq %%k1,%%k1,%%k1");
		RUN("vpgatherqq ymm, mask from k7", 2, "vpxorq %%zmm7,%%zmm7,%%zmm7\n kxnorq %%k7,%%k7,%%k7", "kmovq %%k7,%%k1\n vpxor %%xmm0,%%xmm0,%%xmm0\n vpgatherqq (%1,%%ymm7,1),%%ymm0%{%%k1%}\n kmovq %%k7,%%k2\n vpxor %%xmm3,%%xmm3,%%xmm3\n vpgatherqq (%1,%%ymm7,1),%%ymm3%{%%k2%}");
		RUN("8 loads into zmm with vpinsrq/vinserti", 1, "", "vmovq (%1),%%xmm0\n vpinsrq $1,712(%1),%%xmm0,%%xmm0\n vmovq 1424(%1),%%xmm1\n vpinsrq $1,2136(%1),%%xmm1,%%xmm1\n vmovq 2848(%1),%%xmm2\n vpinsrq $1,3560(%1),%%xmm2,%%xmm2\n vmovq 4272(%1),%%xmm3\n vpinsrq $1,4984(%1),%%xmm3,%%xmm3\n vinserti128 $1,%%xmm1,%%ymm0,%%ymm0\n vinserti128 $1,%%xmm3,%%ymm2,%%ymm2\n vinserti64x4 $1,%%ymm2,%%zmm0,%%zmm0");
		RUN("8 GPR extracts from zmm", 1, "", "vextracti64x4 $1,%%zmm0,%%ymm1\n vextracti128 $1,%%ymm0,%%xmm2\n vextracti128 $1,%%ymm1,%%xmm3\n vmovq %%xmm0,%%rax\n vpextrq $1,%%xmm0,%%rbx\n vmovq %%xmm1,%%rcx\n vpextrq $1,%%xmm1,%%rdx\n vmovq %%xmm2,%%rsi\n vpextrq $1,%%xmm2,%%rdi\n vmovq %%xmm3,%%r8\n vpextrq $1,%%xmm3,%%r9");
		RUN("store zmm, 8 scalar reloads", 1, "", "vmovdqa64 %%zmm0,4096(%1)\n mov 4096(%1),%%rax\n mov 4104(%1),%%rbx\n mov 4112(%1),%%rcx\n mov 4120(%1),%%rdx\n mov 4128(%1),%%rsi\n mov 4136(%1),%%rdi\n mov 4144(%1),%%r8\n mov 4152(%1),%%r9");
		RUN("vpgatherqq zmm latency", 1, "vpxorq %%zmm0,%%zmm0,%%zmm0", "kxnorw %%k1,%%k1,%%k1\n vpgatherqq (%1,%%zmm0,1),%%zmm3%{%%k1%}\n vmovdqa64 %%zmm3,%%zmm0");
		RUN("vpscatterdd zmm (16 x 4 bytes)", 1, "vpxorq %%zmm7,%%zmm7,%%zmm7", "kxnorw %%k1,%%k1,%%k1\n vpscatterdd %%zmm0,(%1,%%zmm7,1)%{%%k1%}");
		RUN("vpconflictd zmm tput", 2, "", "vpconflictd %%zmm0,%%zmm1\n vpconflictd %%zmm0,%%zmm2");
		RUN("64-byte store, aligned", 4, "", "vmovdqu64 %%zmm0,(%1)\n vmovdqu64 %%zmm0,64(%1)\n vmovdqu64 %%zmm0,128(%1)\n vmovdqu64 %%zmm0,192(%1)"); RUN("64-byte store, crossing a line", 4, "", "vmovdqu64 %%zmm0,16(%1)\n vmovdqu64 %%zmm0,144(%1)\n vmovdqu64 %%zmm0,272(%1)\n vmovdqu64 %%zmm0,400(%1)");
		RUN("64-byte load, crossing a line", 4, "", "vmovdqu64 16(%1),%%zmm0\n vmovdqu64 144(%1),%%zmm1\n vmovdqu64 272(%1),%%zmm2\n vmovdqu64 400(%1),%%zmm3");
		RUN("vpblendmb zmm tput", 8, "", "vpblendmb %%zmm0,%%zmm0,%%zmm1%{%%k1%}\n vpblendmb %%zmm0,%%zmm0,%%zmm2%{%%k1%}\n vpblendmb %%zmm0,%%zmm0,%%zmm3%{%%k1%}\n vpblendmb %%zmm0,%%zmm0,%%zmm4%{%%k1%}\n vpblendmb %%zmm0,%%zmm0,%%zmm5%{%%k1%}\n vpblendmb %%zmm0,%%zmm0,%%zmm6%{%%k1%}\n vpblendmb %%zmm0,%%zmm0,%%zmm7%{%%k1%}\n vpblendmb %%zmm0,%%zmm0,%%zmm8%{%%k1%}");
	}
	return 0;
}
