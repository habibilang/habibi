#include <stdio.h>
#include <stdlib.h>
static int cmp(const void*a,const void*b){long x=*(long*)a,y=*(long*)b;return (x>y)-(x<y);}
int main(){long*xs=malloc(2000000*8);long seed=12345;for(int i=0;i<2000000;i++){seed=(seed*1103515245+12345)%2147483648;xs[i]=seed;}
qsort(xs,2000000,8,cmp);printf("%ld %ld %ld\n",xs[0],xs[1000000],xs[1999999]);}
