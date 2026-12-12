/* Real compiler output for the Mach-O linker tests:
   python3 -m ziglang cc -target aarch64-macos -O1 -c macos_hello.c -o macos_hello.o */
#include <stdio.h>
static int counter = 41;
const char *msg = "hello";
static const char *names[] = { "ali", "omar" };
int zeroed[64];
int main(void) {
    counter++;
    zeroed[3] = counter;
    printf("%s %d %s %d\n", msg, counter, names[1], zeroed[3]);
    return 0;
}
