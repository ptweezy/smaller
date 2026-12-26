/*
 * load.c - loads our shared library into a program for Linux before main() begins, also if it is for another system
 *
 * Linux's own loader refuses those, and programs without a loader can't load any. But all systems with ELF files do the same with
 * them: they put its parts into memory, fill in the addresses of functions, and look for names in its table. ci/test-package.sh -f
 * links this to the tests. $LIBRARY is the file, and functions.h has a line FUNCTION(name) for each function of the header. The
 * tests call them through the pointers that get filled in here.
 */
#include "zmash.h"
#include <elf.h>
#include <fcntl.h>
#include <link.h> /* ElfW(), which makes the right type for 32 or 64 bits */
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/auxv.h>
#include <sys/mman.h>
#include <unistd.h>

/* The numbers for "add the library's address here" and "write the address of a function here", of which there are two kinds */
#if defined(__x86_64__)
enum { ADD = R_X86_64_RELATIVE, WRITE = R_X86_64_GLOB_DAT, WRITE2 = R_X86_64_JUMP_SLOT };
#elif defined(__i386__)
enum { ADD = R_386_RELATIVE, WRITE = R_386_GLOB_DAT, WRITE2 = R_386_JMP_SLOT };
#elif defined(__aarch64__)
enum { ADD = R_AARCH64_RELATIVE, WRITE = R_AARCH64_GLOB_DAT, WRITE2 = R_AARCH64_JUMP_SLOT };
#elif defined(__arm__)
enum { ADD = R_ARM_RELATIVE, WRITE = R_ARM_GLOB_DAT, WRITE2 = R_ARM_JUMP_SLOT };
#elif defined(__riscv)
enum { ADD = R_RISCV_RELATIVE, WRITE = __riscv_xlen == 64 ? R_RISCV_64 : R_RISCV_32, WRITE2 = R_RISCV_JUMP_SLOT };
#elif defined(__loongarch__)
enum { ADD = R_LARCH_RELATIVE, WRITE = __loongarch_grlen == 64 ? R_LARCH_64 : R_LARCH_32, WRITE2 = R_LARCH_JUMP_SLOT };
#elif defined(__powerpc64__)
enum { ADD = R_PPC64_RELATIVE, WRITE = R_PPC64_GLOB_DAT, WRITE2 = R_PPC64_JMP_SLOT };
#elif defined(__powerpc__)
enum { ADD = R_PPC_RELATIVE, WRITE = R_PPC_GLOB_DAT, WRITE2 = R_PPC_JMP_SLOT };
#elif defined(__s390x__)
enum { ADD = R_390_RELATIVE, WRITE = R_390_GLOB_DAT, WRITE2 = R_390_JMP_SLOT };
#elif defined(__mips__)
enum { ADD = R_MIPS_REL32, WRITE = R_MIPS_GLOB_DAT, WRITE2 = R_MIPS_JUMP_SLOT };
#elif defined(__sparc__)
enum { ADD = R_SPARC_RELATIVE, WRITE = R_SPARC_GLOB_DAT, WRITE2 = R_SPARC_JMP_SLOT };
#elif defined(__hexagon__)
enum { ADD = 35, WRITE = 33, WRITE2 = 34 };
#else
#  error "This doesn't know the CPU."
#endif

#define FUNCTION(name) __typeof__(name) *load_##name;
#include "functions.h"
#undef FUNCTION

static unsigned char *base; /* where the library is */
static const ElfW(Dyn) *entries;
static const ElfW(Sym) *names;
static const char *strings;

static void stop(const char *why, const char *what)
{
	fprintf(stderr, "load.c: %s %s\n", why, what);
	exit(1);
}

/* What the library says about itself, or 0. Most of these are places in it. */
static ElfW(Addr) entry(long kind)
{
	for (const ElfW(Dyn) *e = entries; e->d_tag; e++)
		if (e->d_tag == kind)
			return e->d_un.d_val;
	return 0;
}

/* BSD's way to ask for the features of the CPU. 25 and 26 are Linux's 16 and 26. */
static int elf_aux_info(int kind, void *to, int size)
{
	unsigned long n = kind == 25 ? getauxval(AT_HWCAP) : 0;
	if (size != sizeof(n))
		return 1;
	memcpy(to, &n, sizeof(n));
	return 0;
}

/* Android's settings. Here, there are none. */
static int system_property_get(const char *name, char *value)
{
	(void)name;
	*value = 0;
	return 0;
}

/* The address of one of the names */
static uintptr_t address(size_t i)
{
	static const struct {
		const char *name;
		void (*at)(void);
	} outside[] = {
#define HAVE(name) { #name, (void (*)(void))name }
		HAVE(abort), HAVE(calloc), HAVE(elf_aux_info), HAVE(free), HAVE(getauxval), HAVE(malloc), HAVE(memcmp), HAVE(memcpy),
		HAVE(memmove), HAVE(memset), { "__system_property_get", (void (*)(void))system_property_get },
	};
	const char *name = strings + names[i].st_name;

	if (names[i].st_shndx)
		return (uintptr_t)base + names[i].st_value;
	for (size_t j = 0; j < sizeof(outside) / sizeof(*outside); j++)
		if (!strcmp(outside[j].name, name))
			return (uintptr_t)outside[j].at;
	stop("the library needs", name);
	return 0;
}

/* A table of places that need an address. Some CPUs have a number in it that gets added (RELA), for others it is at that place (REL). */
static void relocate(ElfW(Addr) table, size_t size, int rela)
{
	for (size_t at = 0; at < size; at += rela ? sizeof(ElfW(Rela)) : sizeof(ElfW(Rel))) {
		const ElfW(Rela) *r = (const void *)(base + table + at);
		uintptr_t *place = (uintptr_t *)(base + r->r_offset), number = rela ? (uintptr_t)r->r_addend : *place;
#if UINTPTR_MAX == UINT32_MAX
		size_t kind = r->r_info & 0xff, name = r->r_info >> 8;
#elif defined(__MIPSEL__)
		size_t kind = r->r_info >> 56, name = r->r_info & 0xffffffff;
#elif defined(__mips__)
		size_t kind = r->r_info & 0xff, name = r->r_info >> 32;
#else
		size_t kind = r->r_info & 0xffffffff, name = r->r_info >> 32;
#endif
		if (kind == ADD && !name)
			*place = (uintptr_t)base + number;
#if defined(__powerpc64__) && _CALL_ELF != 2
		else if (kind == WRITE2) /* A function's address is that of three numbers about it, and these get copied. */
			memcpy(place, (const void *)address(name), 3 * sizeof(*place));
#elif defined(__sparc__)
		else if (kind == WRITE2) { /* This place gets code that jumps to the function. */
			uint32_t *code = (uint32_t *)place;
			uint64_t to = address(name);
			*code++ = 0x0b000000 | (to >> 10 & 0x3fffff);     /* sethi %lm(to), %g5 */
			*code++ = 0x8a116000 | (to & 0x3ff);              /* or %g5, %lo(to), %g5 */
#  if UINTPTR_MAX > UINT32_MAX
			*code++ = 0x03000000 | (uint32_t)(to >> 42);      /* sethi %hh(to), %g1 */
			*code++ = 0x82106000 | (to >> 32 & 0x3ff);        /* or %g1, %hm(to), %g1 */
			*code++ = 0x83287020;                             /* sllx %g1, 32, %g1 */
			*code++ = 0x8a114001;                             /* or %g5, %g1, %g5 */
#  endif
			*code++ = 0x81c16000;                             /* jmp %g5 */
			*code++ = 0x01000000;                             /* nop */
		}
#endif
		else if (kind == WRITE || kind == WRITE2)
			*place = address(name) + (rela ? number : 0);
		else
			stop("this has a relocation of a kind that load.c doesn't know:", strings + names[name].st_name);
	}
}

static void __attribute__((constructor)) load(void)
{
	const char *path = getenv("LIBRARY");
	int file = open(path ? path : "", O_RDONLY);
	const uintptr_t largest = 65536 - 1, page = (uintptr_t)sysconf(_SC_PAGESIZE) - 1; /* sizes of pages of memory */
	uintptr_t size = 0;
	int more = 0; /* for the memory with code */
	ElfW(Ehdr) head;
	ElfW(Phdr) part[16];

	if (file < 0 || pread(file, &head, sizeof(head), 0) != sizeof(head) || head.e_phnum > 16
	    || pread(file, part, head.e_phnum * sizeof(*part), (off_t)head.e_phoff) < 0)
		stop("can't read", path ? path : "$LIBRARY");
	for (int i = 0; i < head.e_phnum; i++)
		if (part[i].p_type == PT_LOAD)
			size = part[i].p_vaddr + part[i].p_memsz;
	base = mmap(NULL, size + largest, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
	if (base == MAP_FAILED)
		stop("there is no memory for", path);
	base = (unsigned char *)(((uintptr_t)base + largest) & ~largest);
	for (int i = 0; i < head.e_phnum; i++)
		if (part[i].p_type == PT_LOAD) {
			if (pread(file, base + part[i].p_vaddr, part[i].p_filesz, (off_t)part[i].p_offset) != (ssize_t)part[i].p_filesz)
				stop("can't read", path);
		} else if (part[i].p_type == PT_DYNAMIC)
			entries = (const void *)(base + part[i].p_vaddr);
#ifdef __aarch64__
	/* If the library has marks where functions begin, the CPU can stop a program that jumps to other places (PROT_BTI). OpenBSD does
	   that with all libraries, Linux only with those that say here that they have the marks. */
	for (int i = 0; i < head.e_phnum; i++) {
		const uint32_t *says = (const void *)(base + part[i].p_vaddr);
		if (part[i].p_type == 0x6474e553 && says[4] == 0xc0000000 && says[6] & 1 && getauxval(AT_HWCAP2) >> 17 & 1)
			more = 0x10;
	}
#endif
	close(file);

	names = (const void *)(base + entry(DT_SYMTAB));
	strings = (const char *)(base + entry(DT_STRTAB));
	relocate(entry(DT_RELA), entry(DT_RELASZ), 1);
	relocate(entry(DT_REL), entry(DT_RELSZ), 0);
	relocate(entry(DT_JMPREL), entry(DT_PLTRELSZ), entry(DT_PLTREL) == DT_RELA);
#ifdef __mips__ /* It has another table: places in the library, and behind them all functions, in the same order as the last names. */
	uintptr_t *table = (uintptr_t *)(base + entry(DT_PLTGOT)), places = entry(DT_MIPS_LOCAL_GOTNO), first = entry(DT_MIPS_GOTSYM);
	for (uintptr_t i = 2; i < places; i++)
		table[i] += (uintptr_t)base;
	for (uintptr_t i = first; i < entry(DT_MIPS_SYMTABNO); i++)
		table[places + i - first] = address(i);
#endif
	/* From now on, code can't be written, and nothing else can be run. */
	for (int i = 0; i < head.e_phnum; i++) {
		unsigned char *from = base + (part[i].p_vaddr & ~page), *to = base + part[i].p_vaddr + part[i].p_memsz;
		int allowed = (part[i].p_flags & PF_R ? PROT_READ : 0) | (part[i].p_flags & PF_W ? PROT_WRITE : 0) | (part[i].p_flags & PF_X ? PROT_EXEC | more : 0);
		if (part[i].p_type != PT_LOAD)
			continue;
#if !defined(__powerpc__) && !defined(__s390x__) && !defined(__hexagon__) /* Not every compiler has it there, and QEMU doesn't need it. */
		__builtin___clear_cache((char *)from, (char *)to);
#endif
		if (mprotect(from, (size_t)(to - from), allowed))
			stop("can't protect the memory of", path);
	}

	/* The second number of this table is how many names there are. */
	for (size_t i = 1; i < ((const uint32_t *)(base + entry(DT_HASH)))[1]; i++) {
#define FUNCTION(name) \
		if (names[i].st_shndx && !strcmp(strings + names[i].st_name, #name)) \
			load_##name = (__typeof__(name) *)address(i);
#include "functions.h"
#undef FUNCTION
	}
#define FUNCTION(name) \
	if (!load_##name) \
		stop("the library doesn't have", #name);
#include "functions.h"
}
