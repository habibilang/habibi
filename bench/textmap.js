const m=new Map();for(let i=0;i<300000;i++){const k="key"+(i%5000);m.set(k,(m.get(k)||0)+1);}console.log(m.size);
