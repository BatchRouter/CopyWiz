/* CopyWiz C API — embed the CopyWiz copy engine from C, C++, C#, Python (ctypes), Go (cgo), ... */
#ifndef COPYWIZ_H
#define COPYWIZ_H

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define CWZ_OK        0  /* everything copied (and verified, if asked) */
#define CWZ_PARTIAL   1  /* some files failed or did not verify, or it was cancelled; see summary json */
#define CWZ_ERR_ARGS  2
#define CWZ_ERR_IO    3  /* source missing / destination not creatable */
#define CWZ_ERR_PANIC 4

typedef struct CwzOptions {
    uint32_t threads;             /* 0 = automatic */
    uint8_t  verify;              /* BLAKE3-verify every file */
    uint8_t  allow_clone;         /* try copy-on-write clones */
    uint8_t  preserve_times;
    uint32_t chunk_threshold_mib; /* files >= this may be copied in parallel chunks */
    uint32_t chunk_mib;
} CwzOptions;

typedef struct CwzSummary {
    uint64_t files_copied;
    uint64_t files_failed;
    uint64_t bytes_copied;
    uint64_t verify_mismatches;
    uint64_t errors_total;
    double   elapsed_secs;
    char    *json;                /* full summary; free with cwz_string_free */
} CwzSummary;

typedef struct CwzCancel CwzCancel;

CwzOptions   cwz_default_options(void);
CwzCancel   *cwz_cancel_new(void);
void        cwz_cancel_trigger(const CwzCancel *c);   /* safe to call from another thread */
void        cwz_cancel_free(CwzCancel *c);

/* Paths are UTF-8. opts, cancel and out may be NULL. Blocks until done. `out` is always filled in
   (with zeros and a NULL json on CWZ_ERR_*). */
int32_t     cwz_copy(const char *src, const char *dst, const CwzOptions *opts,
                    const CwzCancel *cancel, CwzSummary *out);
void        cwz_string_free(char *s);
const char *cwz_version(void);

#ifdef __cplusplus
}
#endif
#endif /* COPYWIZ_H */
