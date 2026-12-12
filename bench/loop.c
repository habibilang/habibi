#include <stdio.h>
int main(){volatile long s=0;long t=0;for(long i=0;i<300000000;i++){t=t+(i%7)*3;}s=t;printf("%ld\n",s);}
