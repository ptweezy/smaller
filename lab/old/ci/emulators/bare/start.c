/*
 * start.c - what every kind of CPU does in its own way: how a program starts without an operating system, prints and ends.
 *
 * ARM and RISC-V have "semihosting" for this: a special breakpoint asks the emulator to do something. PCs and LoongArch have a
 * port for text, and one that turns them off. UEFI and WebAssembly have functions for all of it.
 *
 * With USER_MODE, the program runs on Linux or in an emulator of the CPU alone, so it can't touch anything of the system.
 */
#include "bare.h"
#include <string.h>

#ifdef _WIN32

/* UEFI: these are the parts of its tables that are needed here (https://uefi.org/specs/UEFI/2.11). */
struct header { uint64_t signature; uint32_t revision, size, crc, reserved; };
struct console {
	void *reset;
	size_t (*print)(struct console *, const uint16_t *text);
};
struct runtime {
	struct header header;
	void *others[10];
	void (*reset)(int how, size_t status, size_t size, const void *data);
};
struct table {
	struct header header;
	const uint16_t *vendor;
	uint32_t revision;
	void *input[2], *output_handle;
	struct console *output;
	void *error[2];
	struct runtime *runtime;
};
static struct table *uefi;
char heap_start[8 << 20], *stack_bottom;

size_t efi_main(void *image, struct table *table);
size_t efi_main(void *image, struct table *table)
{
	uefi = table;
	stack_bottom = (char *)&image - (64 << 10);	/* It has at least 128 KB. */
	bare_main();
	return 0;
}
void machine_print(const char *text)
{
	uint16_t part[80];
	while (*text) {
		size_t n = 0;
		for (; *text && n < 77; text++) {
			if (*text == '\n')
				part[n++] = '\r';
			part[n++] = (unsigned char)*text;
		}
		part[n] = 0;
		uefi->output->print(uefi->output, part);
	}
}
_Noreturn void machine_stop(int failed)
{
	for (;;)
		uefi->runtime->reset(2, (size_t)failed, 0, NULL);	/* 2: turn it off */
}

#elif defined(__arm__) || defined(__aarch64__) || defined(__riscv)

/* The same operations on all of them: https://github.com/ARM-software/abi-aa/blob/main/semihosting/semihosting.rst */
#  ifdef __aarch64__
typedef uint64_t word;	/* also with 32-bit pointers */
#  else
typedef unsigned long word;
#  endif
static long semihosting(long operation, const void *argument)
{
#  if defined(__aarch64__)
	register long x0 __asm__("x0") = operation;
	register word x1 __asm__("x1") = (uintptr_t)argument;
	__asm__ volatile("hlt #0xf000" : "+r"(x0) : "r"(x1) : "memory");
	return x0;
#  elif defined(__riscv)
	register long a0 __asm__("a0") = operation;
	register const void *a1 __asm__("a1") = argument;
	/* These three instructions together are the breakpoint. They have to lie in one page, and to be of 4 bytes each. */
	__asm__ volatile(".balign 16\n.option push\n.option norvc\n"
			 "slli x0, x0, 0x1f\nebreak\nsrai x0, x0, 7\n.option pop" : "+r"(a0) : "r"(a1) : "memory");
	return a0;
#  else
	register long r0 __asm__("r0") = operation;
	register const void *r1 __asm__("r1") = argument;
#    if __ARM_ARCH_PROFILE == 'M'
	__asm__ volatile("bkpt 0xab" : "+r"(r0) : "r"(r1) : "memory");
#    elif defined(__thumb__)
	__asm__ volatile("svc 0xab" : "+r"(r0) : "r"(r1) : "memory", "lr");
#    else
	__asm__ volatile("svc 0x123456" : "+r"(r0) : "r"(r1) : "memory", "lr");
#    endif
	return r0;
#  endif
}
void machine_print(const char *text) { semihosting(4, text); }
_Noreturn void machine_stop(int failed)
{
	/* 0x20026 says that the program has ended, and is followed by its exit code. */
	const word reason[2] = { 0x20026, (word)failed };
	for (;;)
		semihosting(0x20, reason);
}

#endif

#ifdef _WIN32
/* The firmware has prepared everything. */

#elif defined(__arm__) && __ARM_ARCH_PROFILE == 'M'

/* The table at the start of memory says where the stack and the program are, and what to call when something is wrong. */
extern char stack_top[];
void _start(void);
#define FAULT (void *)bare_fault
__attribute__((section(".start"), used)) static const void *const vectors[] = {
	stack_top, (void *)_start, FAULT, FAULT, FAULT, FAULT, FAULT, FAULT, FAULT, FAULT, FAULT, FAULT, FAULT, FAULT, FAULT, FAULT
};
__attribute__((noinline)) static void start(void) { bare_main(); }
__attribute__((naked)) void _start(void)
{
	__asm__("ldr r0, =stack_top\n mov sp, r0\n"
#  if defined(__ARM_FP) && !defined(USER_MODE)
		"ldr r0, =0xe000ed88\n ldr r1, [r0]\n ldr r2, =0xf00000\n orrs r1, r2\n str r1, [r0]\n dsb\n isb\n" /* turns the FPU on */
#  endif
		"bl %c0\n .ltorg" :: "i"(start));
}

#elif defined(__arm__)

__asm__(".section .start, \"ax\"\n"
	".global _start\n .type _start, %function\n"
	"_start: ldr r0, =stack_top\n mov sp, r0\n"
#  if defined(__ARM_FP) && !defined(USER_MODE)
	/* turns the FPU on */
	"mrc p15, 0, r0, c1, c0, 2\n orr r0, r0, #0xf00000\n mcr p15, 0, r0, c1, c0, 2\n mov r0, #0x40000000\n vmsr fpexc, r0\n"
#  endif
#  ifndef USER_MODE
	/* The CPU jumps there when something is wrong, always in ARM's own mode. Cortex-R52 starts at a higher level than Cortex-A. */
#    if __ARM_ARCH >= 8
	"ldr r0, =vectors\n mcr p15, 4, r0, c12, c0, 0\n"
#    else
	"ldr r0, =vectors\n mcr p15, 0, r0, c12, c0, 0\n"
#    endif
#  endif
	"bl bare_main\n .ltorg\n"
#  ifndef USER_MODE
	".arm\n .balign 32\n vectors: .rept 8\n b fault\n .endr\n fault: ldr sp, =stack_top\n bl bare_fault\n .ltorg\n"
#  endif
	".previous");

#elif defined(__APPLE__)

char heap_start[80 << 20];
_Alignas(16) char stack_bottom[64 << 10];
/* what Apple's own C library has beside bare.c's functions */
void bzero(void *to, size_t n);
void bzero(void *to, size_t n) { memset(to, 0, n); }
void memset_pattern16(char *to, const char *pattern, size_t n);
void memset_pattern16(char *to, const char *pattern, size_t n)
{
	for (size_t i = 0; i < n; i++)
		to[i] = pattern[i % 16];
}
int sysctlbyname(const char *name, int *value, size_t *size, const void *new_value, size_t new_size);
int sysctlbyname(const char *name, int *value, size_t *size, const void *new_value, size_t new_size)
{
	(void)name, (void)size, (void)new_value, (void)new_size;
	*value = 1;	/* The emulated CPU has all extensions. */
	return 0;
}
__asm__(".globl _start\n .p2align 2\n"
	"_start: adrp x0, _stack_bottom@PAGE\n add x0, x0, _stack_bottom@PAGEOFF\n add sp, x0, #16, lsl #12\n b _bare_main\n");

#elif defined(__aarch64__)

#  ifdef __ILP32__
/* This is how Linux says what the CPU can do. The emulated one can do everything. */
unsigned long getauxval(unsigned long what);
unsigned long getauxval(unsigned long what) { (void)what; return ~0ul; }
#  endif
__asm__(".section .start, \"ax\"\n"
	".global _start\n"
	"_start: ldr w0, =stack_top\n mov sp, x0\n"	/* It is below 4 GB. */
#  ifdef SHADOW_STACK	/* It goes up from here. The library doesn't need all of the heap. */
	"ldr x18, =heap_end - 4096\n"
#  endif
#  ifndef USER_MODE
	"ldr x0, =vectors\n msr vbar_el1, x0\n"
#    ifdef __ARM_FP
	"mov x0, #0x300000\n msr cpacr_el1, x0\n isb\n"	/* allows the use of the SIMD registers */
#    endif
#  endif
	"b bare_main\n .ltorg\n"
	".balign 2048\n vectors: .rept 16\n b bare_fault\n .balign 128\n .endr\n .previous");

#elif defined(__riscv)

__asm__(".section .start, \"ax\"\n"
	".global _start\n"
	"_start: la sp, stack_top\n"
#  ifdef SHADOW_STACK
	"la gp, heap_end - 4096\n"
#  endif
#  ifndef USER_MODE
	".option push\n .option arch, +zicsr\n"
	"la t0, fault\n csrw mtvec, t0\n"
#    ifdef __riscv_flen
	"li t0, 0x2000\n csrs mstatus, t0\n"		/* turns the FPU on */
#    endif
	".option pop\n"
#  endif
	"call bare_main\n"
	".balign 4\n fault: call bare_fault\n .previous");

#elif defined(__x86_64__)

static void out(uint16_t port, uint8_t value) { __asm__ volatile("outb %0, %1" :: "a"(value), "Nd"(port)); }
void machine_print(const char *text)
{
	while (*text)
		out(0xe9, (uint8_t)*text++);	/* -debugcon stdio */
}
_Noreturn void machine_stop(int failed)
{
	if (failed)
		out(0xf4, 1);		/* -device isa-debug-exit,iobase=0xf4: the exit code is 3 */
	else
		__asm__ volatile("outw %0, %1" :: "a"((uint16_t)0x2000), "Nd"((uint16_t)0x604));	/* turns the computer off */
	for (;;)
		__asm__ volatile("hlt");
}
/* The emulator starts it in 32-bit mode, where this note says (see "PVH" in Xen's documentation). */
__asm__(".pushsection .note.start, \"a\", @note\n"
	".long 4, 8, 18\n .asciz \"Xen\"\n .quad start32\n .popsection\n"
	".section .start, \"ax\"\n .code32\n"
	".global _start\n _start: start32:\n"
	"movl $stack_top, %esp\n"
	/* The first gigabyte gets the same addresses as before, in pages of 2 MB. */
	"movl $page_directory, %edi\n xorl %ecx, %ecx\n"
	"1: movl %ecx, %eax\n shll $21, %eax\n orl $0x83, %eax\n movl %eax, (%edi, %ecx, 8)\n incl %ecx\n cmpl $512, %ecx\n jne 1b\n"
	"movl $page_directory + 3, page_table3\n movl $page_table3 + 3, page_table4\n movl $page_table4, %eax\n movl %eax, %cr3\n"
	"movl %cr4, %eax\n orl $0x20, %eax\n movl %eax, %cr4\n"				/* large addresses */
	"movl $0xc0000080, %ecx\n rdmsr\n orl $0x100, %eax\n wrmsr\n"			/* 64-bit mode */
#  ifdef __SSE2__
	"movl %cr4, %eax\n orl $0x600, %eax\n movl %eax, %cr4\n"			/* SIMD registers */
	"movl %cr0, %eax\n andl $~4, %eax\n orl $0x80000002, %eax\n movl %eax, %cr0\n"	/* and pages */
#  else
	"movl %cr0, %eax\n orl $0x80000004, %eax\n movl %eax, %cr0\n"			/* pages, but no SIMD or floating point */
#  endif
	"lgdt descriptor\n ljmp $8, $2f\n"
	".code64\n 2: xorl %eax, %eax\n movl %eax, %ds\n movl %eax, %es\n movl %eax, %ss\n call bare_main\n"
	".balign 8\n segments: .quad 0, 0x00209a0000000000\n descriptor: .word 15\n .long segments\n .previous\n"
	".local page_directory, page_table3, page_table4\n"
	".comm page_directory, 4096, 4096\n .comm page_table3, 4096, 4096\n .comm page_table4, 4096, 4096");

#elif defined(__loongarch__)

void machine_print(const char *text)
{
	while (*text)
		*(volatile uint8_t *)0x1fe001e0 = (uint8_t)*text++;	/* a serial port */
}
_Noreturn void machine_stop(int failed)
{
	(void)failed;	/* There is no exit code. The text has to be enough. */
	for (;;)
		*(volatile uint8_t *)0x100e001c = 0x34;	/* turns the computer off */
}
__asm__(".section .start, \"ax\"\n"
	".global _start\n"
	"_start: la.pcrel $sp, stack_top\n"
	"la.pcrel $t0, fault\n csrwr $t0, 0xc\n"
#  ifdef __loongarch_hard_float
	"ori $t0, $zero, 3\n csrwr $t0, 2\n"		/* turns the FPU and the SIMD registers on */
#  endif
	"bl bare_main\n"
	".balign 4096\n fault: bl bare_fault\n .previous");

#elif defined(__wasm__)

/* wasm.mjs has the functions and calls bare_main(). */

#endif
