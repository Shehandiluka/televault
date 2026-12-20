/* TeleVault C ABI v1 — see core/rust/crates/tv-ffi/src/lib.rs */
#ifndef TV_FFI_H
#define TV_FFI_H
#ifdef __cplusplus
extern "C" {
#endif
/* JSON request in, JSON response out. Never returns NULL. Free with tv_string_free. */
char *tv_call(const char *request_json);
void tv_string_free(char *s);
/* Ask running backup jobs to stop at the next chunk. Thread-safe. */
void tv_request_stop(void);
#ifdef __cplusplus
}
#endif
#endif
