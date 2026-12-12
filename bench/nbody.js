const a={x:0,y:0,vx:0,vy:0.1},b={x:1,y:0,vx:0,vy:0};
for(let i=0;i<20000000;i++){const dx=b.x-a.x,dy=b.y-a.y,d2=dx*dx+dy*dy+0.01,inv=0.001/(d2*Math.sqrt(d2));a.vx+=dx*inv;a.vy+=dy*inv;b.vx-=dx*inv;b.vy-=dy*inv;a.x+=a.vx*0.01;a.y+=a.vy*0.01;b.x+=b.vx*0.01;b.y+=b.vy*0.01}
console.log(a.x.toFixed(4),b.y.toFixed(4))
