/* Counters for the library's PROF() and PROF_ADD(), see lab/prof_decode.c. Only used with -DZMASH_PROFILE. */
#ifndef PROF_H
#define PROF_H
#include <stdint.h>
#if defined(__x86_64__)
#include <x86intrin.h>
#define PROF_TICK() __rdtsc()
#else
#include <time.h>
#define PROF_TICK() clock_gettime_nsec_np(CLOCK_UPTIME_RAW)
#endif
struct prof { uint64_t tables, header, scan, lanes, meet, replay, single, total; long blocks, single_out, steps, calls, fixes, meets, failed, useful, slow, rounds, segments, extra; };
extern struct prof prof;
#define PROF(name, ...) uint64_t prof_##name = PROF_TICK(); __VA_ARGS__; prof.name += PROF_TICK() - prof_##name
#define PROF_ADD(name, n) (prof.name += (n))
#endif
