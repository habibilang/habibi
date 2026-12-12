const sq=x=>x*x;const clamp=(x,lo,hi)=>x<lo?lo:x>hi?hi:x;
let t=0;for(let i=0;i<100000000;i++)t+=clamp(sq(i%1000),10,500000);console.log(t);
