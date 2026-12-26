#include "../library.h"
#include "qpl/qpl.h"
typedef struct { qpl_job *j; int level, fmt; } cc;
static qpl_job *job(void) { uint32_t n; qpl_job *j; if (qpl_get_job_size(qpl_path_software, &n) != QPL_STS_OK) return NULL; j = malloc(n); if (qpl_init_job(qpl_path_software, j) != QPL_STS_OK) { free(j); return NULL; } return j; }
static const uint32_t ff[] = { QPL_FLAG_OMIT_CHECKSUMS, QPL_FLAG_ZLIB_MODE, QPL_FLAG_GZIP_MODE };
static void *c_new(int level, int fmt, size_t hint) { cc *c = malloc(sizeof *c); (void)hint; c->j = job(); c->level = level; c->fmt = fmt; return c; }
static void c_free(void *p) { cc *c = p; qpl_fini_job(c->j); free(c->j); free(c); }
static size_t c_run(void *p, const uint8_t *in, size_t n, uint8_t *out, size_t cap) {
	cc *c = p; qpl_job *j = c->j;
	j->op = qpl_op_compress; j->level = c->level == 1 ? qpl_default_level : qpl_high_level;
	j->next_in_ptr = (uint8_t *)in; j->available_in = (uint32_t)n; j->next_out_ptr = out; j->available_out = (uint32_t)cap;
	j->flags = QPL_FLAG_FIRST | QPL_FLAG_LAST | QPL_FLAG_DYNAMIC_HUFFMAN | QPL_FLAG_OMIT_VERIFY | ff[c->fmt];
	return qpl_execute_job(j) == QPL_STS_OK ? j->total_out : R_FAIL;
}
static size_t c_once(int level, int fmt, const uint8_t *in, size_t n, uint8_t *out, size_t cap) { cc c = { job(), level, fmt }; size_t r = c_run(&c, in, n, out, cap); qpl_fini_job(c.j); free(c.j); return r; }
static void *d_new(int fmt) { return c_new(1, fmt, 0); }
static size_t d_run(void *p, const uint8_t *in, size_t n, uint8_t *out, size_t outlen) {
	cc *c = p; qpl_job *j = c->j;
	j->op = qpl_op_decompress; j->next_in_ptr = (uint8_t *)in; j->available_in = (uint32_t)n; j->next_out_ptr = out; j->available_out = (uint32_t)outlen;
	j->flags = QPL_FLAG_FIRST | QPL_FLAG_LAST | ff[c->fmt];
	return qpl_execute_job(j) == QPL_STS_OK ? j->total_out : R_FAIL;
}
static size_t d_once(int fmt, const uint8_t *in, size_t n, uint8_t *out, size_t outlen) { cc c = { job(), 1, fmt }; size_t r = d_run(&c, in, n, out, outlen); qpl_fini_job(c.j); free(c.j); return r; }
static const int lv[] = { 1, 3 };
static const library R = { "qpl-sw", VER, lv, 2, R_ALLFMT, c_new, c_run, c_free, d_new, d_run, c_free, 0, 0, 0, 0, c_once, d_once };
const library *library_get(void) { return &R; }
