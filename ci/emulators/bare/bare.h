/* What start.c does for bare.c, in another way on every kind of computer */
#include <stddef.h>
#include <stdint.h>

/* Prints this. */
void machine_print(const char *text);
/* Ends the emulator, with an exit code that says whether something failed, if it can do that. */
_Noreturn void machine_stop(int failed);
/* start.c calls this first. */
void bare_main(void);
/* Something went wrong that only the CPU noticed, such as an instruction that it doesn't know. */
_Noreturn void bare_fault(void);

/* The memory for malloc() goes up from heap_start, and the stack goes down from stack_top. */
#if defined(__wasm__)
/* The linker says where they are, but calls them something else. */
#  define stack_bottom __stack_low
#  define heap_start __heap_base
#  define heap_end __heap_end
#endif
#ifdef _WIN32	/* UEFI. Its linker doesn't take bare.ld, and neither does Apple's. */
extern char heap_start[8 << 20], *stack_bottom;
#  define heap_end (heap_start + sizeof(heap_start))
#elif defined(__APPLE__)
extern char heap_start[80 << 20], stack_bottom[64 << 10];
#  define heap_end (heap_start + sizeof(heap_start))
#else
extern char stack_bottom[], heap_start[], heap_end[];	/* from bare.ld */
#endif
