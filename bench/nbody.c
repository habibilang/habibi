#include <stdio.h>
#include <math.h>
typedef struct{double x,y,vx,vy;}P;
int main(){P a={0,0,0,0.1},b={1,0,0,0};for(long i=0;i<20000000;i++){double dx=b.x-a.x,dy=b.y-a.y,d2=dx*dx+dy*dy+0.01,inv=0.001/(d2*sqrt(d2));a.vx+=dx*inv;a.vy+=dy*inv;b.vx-=dx*inv;b.vy-=dy*inv;a.x+=a.vx*0.01;a.y+=a.vy*0.01;b.x+=b.vx*0.01;b.y+=b.vy*0.01;}printf("%.4f %.4f\n",a.x,b.y);}
