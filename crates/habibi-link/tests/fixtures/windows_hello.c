typedef unsigned long DWORD; typedef void* HANDLE;
__declspec(dllimport) HANDLE __stdcall GetStdHandle(DWORD);
__declspec(dllimport) int __stdcall WriteFile(HANDLE, const void*, DWORD, DWORD*, void*);
__declspec(dllimport) void __stdcall ExitProcess(unsigned);
static const char msg[] = "Hello from a linked PE\n";
static int counter = 5;
int helper(int x) { return x + counter; }
int main(void) {
  DWORD n; WriteFile(GetStdHandle((DWORD)-11), msg, sizeof msg - 1, &n, 0);
  return helper(37);
}
