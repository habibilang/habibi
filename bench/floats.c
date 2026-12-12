#include <stdio.h>
#include <math.h>
int main(){double x=0;for(long i=0;i<50000000;i++){x=x+sqrt(1.0+0.5*x)/3.0;}printf("%.4f\n",x);}
