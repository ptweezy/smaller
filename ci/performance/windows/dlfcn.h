/* What bench/bench.c needs and Windows doesn't have. On Windows, others.py tells gcc to look for headers in this folder. */
#define WIN32_LEAN_AND_MEAN
#include <direct.h>
#include <fcntl.h>
#include <io.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <sys/stat.h>
#include <windows.h>

#define RTLD_NOW 0
#define RTLD_LOCAL 0
static const char *last_path;
static inline void *dlopen(const char *path, int how) { (void)how; return (void *)LoadLibraryA(last_path = path); }
static inline void *dlsym(void *library, const char *name) { return (void *)GetProcAddress((HMODULE)library, name); }
static inline const char *dlerror(void) { static char text[300]; snprintf(text, sizeof text, "%s: error %lu of Windows", last_path, GetLastError()); return text; }

/* Whole pages. What malloc returns never begins with a page, so free can tell them apart. */
static inline int posix_memalign(void **p, size_t align, size_t n) { (void)align; *p = VirtualAlloc(NULL, n, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE); return !*p; }
static inline void free_any(void *p) { if ((uintptr_t)p % 4096) free(p); else if (p) VirtualFree(p, 0, MEM_RELEASE); }
#define free free_any
#define mkdir(path, mode) _mkdir(path)
static inline int link(const char *from, const char *to) { return !CreateHardLinkA(to, from, NULL); }

/* No line ends with two characters */
static void __attribute__((constructor)) binary(void) { _setmode(1, _O_BINARY); }
