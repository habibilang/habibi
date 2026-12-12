#include <stdio.h>
int main(){long inside=0;for(int py=0;py<600;py++)for(int px=0;px<800;px++){double cr=px/800.0*3.5-2.5,ci=py/600.0*2-1,zr=0,zi=0;int k=0;while(k<200&&zr*zr+zi*zi<4){double t=zr*zr-zi*zi+cr;zi=2*zr*zi+ci;zr=t;k++;}if(k==200)inside++;}printf("%ld\n",inside);}
