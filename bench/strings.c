#include <stdio.h>
#include <stdlib.h>
#include <string.h>
int main(){char*s=malloc(1);s[0]=0;size_t l=0;for(int i=0;i<20000;i++){char*n=malloc(l+3);memcpy(n,s,l);memcpy(n+l,"ab",3);free(s);s=n;l+=2;}
long n=0;char b[32];for(int i=0;i<300000;i++){n+=snprintf(b,32,"x%d",i);}printf("%zu %ld\n",l,n);}
