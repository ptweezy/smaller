#include "CPP/Common/MyInitGuid.h"
#include "CPP/Common/Common.h"
#include "CPP/7zip/Compress/DeflateEncoder.h"
#include "CPP/7zip/Compress/DeflateDecoder.h"
#include "CPP/7zip/Common/StreamObjects.h"
#include "../library.h"
/* 7-Zip's own levels 1-9, and 10 = -mx=9 -mfb=258 -mpass=15. */
using namespace NCompress::NDeflate;
struct cc { NEncoder::CCOMCoder *e; CMyComPtr<ICompressCoder> h; };
static void *c_new(int level, int fmt, size_t) {
	if (fmt != R_RAW) return NULL;
	cc *c = new cc; c->e = new NEncoder::CCOMCoder; c->h = c->e;
	PROPID id[3] = { NCoderPropID::kLevel, NCoderPropID::kNumPasses, NCoderPropID::kNumFastBytes }; PROPVARIANT v[3];
	for (int i = 0; i < 3; i++) v[i].vt = VT_UI4;
	v[0].ulVal = level > 9 ? 9 : level; v[1].ulVal = 15; v[2].ulVal = 258;
	if (c->e->BaseSetEncoderProperties2(id, v, level > 9 ? 3 : 1) != S_OK) return NULL;
	return c;
}
static void c_free(void *p) { delete (cc *)p; }
static size_t c_run(void *p, const uint8_t *in, size_t n, uint8_t *out, size_t cap) {
	cc *c = (cc *)p; CBufInStream *is = new CBufInStream; CMyComPtr<ISequentialInStream> i = is; is->Init(in, n);
	CBufPtrSeqOutStream *os = new CBufPtrSeqOutStream; CMyComPtr<ISequentialOutStream> o = os; os->Init(out, cap);
	return c->e->BaseCode(i, o, NULL, NULL, NULL) == S_OK ? os->GetPos() : R_FAIL;
}
struct dc { NDecoder::CCOMCoder *d; CMyComPtr<ICompressCoder> h; };
static void *d_new(int fmt) { if (fmt != R_RAW) return NULL; dc *d = new dc; d->d = new NDecoder::CCOMCoder; d->h = d->d; return d; }
static void d_free(void *p) { delete (dc *)p; }
static size_t d_run(void *p, const uint8_t *in, size_t n, uint8_t *out, size_t outlen) {
	dc *d = (dc *)p; CBufInStream *is = new CBufInStream; CMyComPtr<ISequentialInStream> i = is; is->Init(in, n);
	CBufPtrSeqOutStream *os = new CBufPtrSeqOutStream; CMyComPtr<ISequentialOutStream> o = os; os->Init(out, outlen);
	UInt64 sz = outlen; HRESULT r = d->h->Code(i, o, NULL, &sz, NULL);
	return r == S_OK ? os->GetPos() : R_FAIL;
}
static const int lv[] = { 1, 3, 5, 7, 9, 10 };
static const library R = { "7zip", VER, lv, 6, 1u, c_new, c_run, c_free, d_new, d_run, d_free, 0, 0, 0, 0 };
extern "C" const library *library_get(void) { return &R; }
