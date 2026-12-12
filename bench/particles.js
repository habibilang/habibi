const ps=[];for(let i=0;i<1000;i++)ps.push({x:i,y:i*0.5,vx:1,vy:-0.5});
for(let s=0;s<5000;s++)for(const p of ps){p.x+=p.vx*0.01;p.y+=p.vy*0.01;if(p.x>500)p.vx=-p.vx;if(p.y<0)p.vy=-p.vy;}
let sx=0;for(const p of ps)sx+=p.x+p.y;console.log(sx);
