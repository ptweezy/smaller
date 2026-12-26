/* stack_pointer.c - two functions that the C library for WASI 0.3 has, and the one for WASI 0.1 doesn't
 *
 * Programs for WASI 0.3 can have several stacks, so their functions don't use the stack pointer directly, but ask for it. rustc and
 * its libraries do that, too. The programs in C are for WASI 0.1, whose C library is easier to get, so this adds what is missing. */
__asm__(
	".globaltype __stack_pointer, i32\n"
	".globl __wasm_get_stack_pointer\n"
	".type __wasm_get_stack_pointer, @function\n"
	"__wasm_get_stack_pointer:\n"
	".functype __wasm_get_stack_pointer () -> (i32)\n"
	"global.get __stack_pointer\n"
	"end_function\n"
	".globl __wasm_set_stack_pointer\n"
	".type __wasm_set_stack_pointer, @function\n"
	"__wasm_set_stack_pointer:\n"
	".functype __wasm_set_stack_pointer (i32) -> ()\n"
	"local.get 0\n"
	"global.set __stack_pointer\n"
	"end_function\n");
