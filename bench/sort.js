const xs=new Float64Array(2000000);let seed=12345n;for(let i=0;i<2000000;i++){seed=(seed*1103515245n+12345n)%2147483648n;xs[i]=Number(seed)}xs.sort();console.log(xs[0],xs[1000000],xs[1999999])
