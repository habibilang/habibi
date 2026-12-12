typedef unsigned long DWORD; typedef unsigned long long usize; typedef void* HANDLE;
__declspec(dllimport) HANDLE __stdcall GetStdHandle(DWORD);
__declspec(dllimport) int __stdcall WriteFile(HANDLE, const void*, DWORD, DWORD*, void*);
__declspec(dllimport) void __stdcall ExitProcess(unsigned);
typedef struct { usize len; const char* p; } S;
static S pool[8]; static int next;
void* hb_str_lit(const char* p, usize n) { S* s = &pool[next++ & 7]; s->len = n; s->p = p; return s; }
void hb_println(void* x) { S* s = x; DWORD n; HANDLE h = GetStdHandle((DWORD)-11); WriteFile(h, s->p, (DWORD)s->len, &n, 0); WriteFile(h, "\n", 1, &n, 0); }
void hb_release(void* x) { (void)x; }
unsigned char hb_error_check(void) { return 0; }
void hb_report(void) {}
void hb_uncaught(void) { ExitProcess(1); }
void hb_set_args(int c, const char** v) { (void)c; (void)v; }
