#include "InC.h"
#include <zmash/zmash.h>

unsigned long in_c(void) {
	return zmash_crc32(0, "123456789", 9);
}
