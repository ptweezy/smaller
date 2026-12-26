/*
 * Where everything goes in memory. The emulator loads the program right there, so nothing has to be copied at the start.
 * The linker gets CODE and DATA, the addresses of the memory for these: --defsym=CODE=0x80000000
 */
ENTRY(_start)
SECTIONS
{
	. = CODE;
	.text : { KEEP(*(.start)) *(.text .text.*) *(.rodata .rodata.* .srodata .srodata.*) }
	.note : { KEEP(*(.note.start)) }
	/* Programs can't execute this. If it were in the same page as the end of the code, they couldn't execute that either. */
	. = ALIGN(4096);
	.ARM.exidx : { *(.ARM.exidx .ARM.exidx.*) }
	. = DEFINED(DATA) ? DATA : ALIGN(4096);
	.data : { *(.data .data.* .sdata .sdata.* .got .got.* .toc) }
	.bss : {
		*(.bss .bss.* .sbss .sbss.* COMMON)
		. = ALIGN(16);
		stack_bottom = .;
		. += 64K;
		stack_top = .;
		heap_start = .;
		. += DEFINED(DATA) ? 8M : 80M; /* The highest level takes 73 MB. */
		heap_end = .;
	}
	/DISCARD/ : { *(.comment .note.GNU-stack .eh_frame .ARM.attributes .riscv.attributes .llvm_addrsig) }
}
ASSERT(DEFINED(DATA) ? heap_end - DATA <= 16M : 1, "These computers have only 16 MB of memory, but this needs more.")
