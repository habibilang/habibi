/* A tiny stand-in for libhabibi_rt.a, enough for examples/hello.habibi.
   Built with: python3 -m ziglang cc -target aarch64-linux-gnu -O1 -c arm64_stub_rt.c -o arm64_stub_rt.o
   It lets the arm64 ELF linker be tested without the Rust standard library for aarch64. */
#include <stdio.h>
#include <stdlib.h>
typedef struct { unsigned long len; const char* p; } S;
static S pool[8]; static int next;
void* hb_str_lit(const char* p, unsigned long n) { S* s = &pool[next++ & 7]; s->len = n; s->p = p; return s; }
void hb_println(void* x) { S* s = x; fwrite(s->p, 1, s->len, stdout); fputc('\n', stdout); }
void hb_release(void* x) { (void)x; }
unsigned char hb_error_check(void) { return 0; }
void hb_report(void) {}
void hb_uncaught(void) { exit(1); }
void hb_set_args(int c, const char** v) { (void)c; (void)v; }
