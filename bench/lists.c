#include <stdio.h>
#include <stdlib.h>
int main(){long cap=1,n=0;long*xs=malloc(8);for(long i=0;i<10000000;i++){if(n==cap){cap*=2;xs=realloc(xs,cap*8);}xs[n++]=i;}
long t=0;for(long i=0;i<n;i++)t+=xs[i];for(long i=0;i<10000000;i++)t+=xs[i]%3;printf("%ld\n",t);}
