#include <stdio.h>
#include <stdlib.h>
int main(){long n=20000000;char*c=calloc(n+1,1);long k=0;for(long i=2;i<=n;i++){if(!c[i]){k++;for(long j=i*i;j<=n;j+=i)c[j]=1;}}printf("%ld\n",k);}
