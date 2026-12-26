// C entry points for klauspost/compress/flate; bench/adapters/ad_go.c wraps them.
package main

import "C"
import (
	"bytes"
	"errors"
	"io"
	"unsafe"

	"github.com/klauspost/compress/flate"
)

type sink struct {
	b []byte
	n int
}

func (s *sink) Write(p []byte) (int, error) {
	if len(p) > len(s.b)-s.n {
		return 0, errors.New("full")
	}
	s.n += copy(s.b[s.n:], p)
	return len(p), nil
}

var writers = map[int]*flate.Writer{}
var reader io.ReadCloser
var src bytes.Reader

//export KpCompress
func KpCompress(level C.int, i unsafe.Pointer, n C.size_t, o unsafe.Pointer, cap C.size_t) C.size_t {
	s := sink{b: unsafe.Slice((*byte)(o), int(cap))}
	w := writers[int(level)]
	if w == nil {
		w, _ = flate.NewWriter(&s, int(level))
		writers[int(level)] = w
	} else {
		w.Reset(&s)
	}
	if _, err := w.Write(unsafe.Slice((*byte)(i), int(n))); err != nil {
		return ^C.size_t(0)
	}
	if w.Close() != nil {
		return ^C.size_t(0)
	}
	return C.size_t(s.n)
}

//export KpDecompress
func KpDecompress(i unsafe.Pointer, n C.size_t, o unsafe.Pointer, outlen C.size_t) C.size_t {
	src.Reset(unsafe.Slice((*byte)(i), int(n)))
	if reader == nil {
		reader = flate.NewReader(&src)
	} else {
		reader.(flate.Resetter).Reset(&src, nil)
	}
	k, err := io.ReadFull(reader, unsafe.Slice((*byte)(o), int(outlen)))
	if err != nil {
		return ^C.size_t(0)
	}
	return C.size_t(k)
}

// The same with a new writer or reader, as if nothing had been there before

//export KpCompressOnce
func KpCompressOnce(level C.int, i unsafe.Pointer, n C.size_t, o unsafe.Pointer, cap C.size_t) C.size_t {
	delete(writers, int(level))
	return KpCompress(level, i, n, o, cap)
}

//export KpDecompressOnce
func KpDecompressOnce(i unsafe.Pointer, n C.size_t, o unsafe.Pointer, outlen C.size_t) C.size_t {
	reader = nil
	return KpDecompress(i, n, o, outlen)
}

func main() {}
