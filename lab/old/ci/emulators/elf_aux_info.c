/* FreeBSD's and OpenBSD's function that says what the CPU can do, for programs that run their static library on Linux. The bits
   mean the same on all three. */
#include <string.h>
#include <sys/auxv.h>

int elf_aux_info(int what, void *to, int size);
int elf_aux_info(int what, void *to, int size)
{
	const unsigned long bits = getauxval(AT_HWCAP);
	if (what != 25 || size != (int)sizeof(bits))
		return 22;
	memcpy(to, &bits, sizeof(bits));
	return 0;
}
