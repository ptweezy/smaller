/* aligned_alloc for bench/adapters/ad_isal.c, which only wants to be fast */
#include_next <stdlib.h>
#define aligned_alloc(align, n) malloc(n)
