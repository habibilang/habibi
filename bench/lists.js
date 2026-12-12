const xs=[];for(let i=0;i<10000000;i++)xs.push(i);let t=0;for(const x of xs)t+=x;for(let i=0;i<10000000;i++)t+=xs[i]%3;console.log(t)
