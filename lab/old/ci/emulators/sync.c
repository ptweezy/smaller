/* Zig's C library uses atomic operations. CPUs before ARMv6 have none, so the compiler calls these functions for them, but Zig
   doesn't bring them along (https://github.com/ziglang/zig/issues/25403). On Linux, the kernel has one that does the work:
   Documentation/arch/arm/kernel_user_helpers.rst */
#include <stdint.h>

/* If the value at p is still "old", it becomes "new". Returns 0 if that has worked. */
typedef int change(uint32_t old, uint32_t new, volatile uint32_t *p);

/* Returns the value that was at p. If it was "old", or always if there is no "old", it's "new" now. */
static uint32_t swap(uintptr_t p, uint32_t mask, const uint32_t *old, uint32_t new)
{
	volatile uint32_t *word = (volatile uint32_t *)(p & ~(uintptr_t)3);
	const unsigned shift = (p & 3) * 8;

	for (;;) {
		uint32_t before = *word, value = before >> shift & mask;
		if (old && value != *old)
			return value;
		if (!((change *)0xffff0fc0)(before, (before & ~(mask << shift)) | new << shift, word))
			return value;
	}
}

/* The compiler doesn't accept functions with these names, but only what they are called in the program. */
#define FUNCTIONS(size, type) \
	type if_##size(type *p, type old, type new) __asm__("__sync_val_compare_and_swap_" #size); \
	type always_##size(type *p, type new) __asm__("__sync_lock_test_and_set_" #size); \
	type if_##size(type *p, type old, type new) \
	{ \
		const uint32_t o = old; \
		return (type)swap((uintptr_t)p, (type)-1, &o, new); \
	} \
	type always_##size(type *p, type new) \
	{ \
		return (type)swap((uintptr_t)p, (type)-1, 0, new); \
	}
FUNCTIONS(1, uint8_t)
FUNCTIONS(2, uint16_t)
FUNCTIONS(4, uint32_t)
