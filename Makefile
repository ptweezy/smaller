# make            the library: build/libzmash.a and build/libzmash.so (.dylib on macOS)
# make check      tests, plain and with the address and undefined behaviour sanitizers
# make fuzz       fuzzes for FUZZ_TIME seconds (needs clang with libFuzzer; otherwise use make fuzz-standalone)
# The tests need zlib. ZLIB_CFLAGS and ZLIB_LIBS say where it is.
CC ?= cc
CFLAGS ?= -O2
B ?= build
ZLIB_LIBS ?= -lz
FUZZ_TIME ?= 60
JOBS ?= 4

ALL_CFLAGS = -std=gnu11 -Wall -Wextra -Wshadow -Wstrict-prototypes -Wvla -fvisibility=hidden $(CFLAGS)
TEST_CFLAGS = -std=gnu11 -Wall -Wextra $(ZLIB_CFLAGS)
SAN = -g -O1 -fsanitize=address,undefined -fno-sanitize-recover=undefined
SRC = $(wildcard src/*.c)
HDR = $(wildcard src/*.h) include/zmash.h
OBJ = $(SRC:src/%.c=$B/%.o)
SOEXT = $(if $(filter Darwin,$(shell uname -s)),dylib,so)
TESTS = test_decompress test_compress

all: $B/libzmash.a $B/libzmash.$(SOEXT)
$B:
	mkdir -p $@
$B/%.o: src/%.c $(HDR) | $B
	$(CC) $(ALL_CFLAGS) -fPIC -c $< -o $@
$B/libzmash.a: $(OBJ)
	rm -f $@
	ar rcs $@ $(OBJ)
$B/libzmash.$(SOEXT): $(OBJ)
	$(CC) -shared $(CFLAGS) $(OBJ) -o $@

$B/%: tests/%.c tests/util.h $B/libzmash.a
	$(CC) $(TEST_CFLAGS) $(CFLAGS) $< $B/libzmash.a $(ZLIB_LIBS) -o $@
$B/%-san: tests/%.c tests/util.h $(SRC) $(HDR) | $B
	$(CC) $(TEST_CFLAGS) $(SAN) $< $(SRC) $(ZLIB_LIBS) -o $@
check: $(TESTS:%=$B/%) $(TESTS:%=$B/%-san)
	for t in $(TESTS); do $B/$$t 1 || exit 1; done
	for s in 2 3; do for t in $(TESTS); do echo $B/$$t-san $$s 40; done; done | xargs -P $(JOBS) -I{} sh -c '{} || exit 255'

$B/fuzz_decompress: fuzz/fuzz_decompress.c tests/util.h $(SRC) $(HDR) | $B
	clang $(TEST_CFLAGS) -g -O1 -fsanitize=fuzzer,address,undefined -fno-sanitize-recover=undefined $< $(SRC) $(ZLIB_LIBS) -o $@
$B/fuzz_decompress-standalone: fuzz/fuzz_decompress.c tests/util.h $(SRC) $(HDR) | $B
	$(CC) $(TEST_CFLAGS) $(SAN) -DSTANDALONE $< $(SRC) $(ZLIB_LIBS) -o $@
fuzz: $B/fuzz_decompress
	mkdir -p $B/corpus && cd $B && ./fuzz_decompress corpus -max_total_time=$(FUZZ_TIME) -max_len=600 -jobs=$(JOBS) -workers=$(JOBS) -print_final_stats=1 >/dev/null 2>&1; grep -h "Done\|ERROR\|SUMMARY" fuzz-*.log
fuzz-standalone: $B/fuzz_decompress-standalone
	seq $(JOBS) | xargs -P $(JOBS) -I{} $B/fuzz_decompress-standalone $(FUZZ_TIME) {}

clean:
	rm -rf $B
.PHONY: all check fuzz fuzz-standalone clean
