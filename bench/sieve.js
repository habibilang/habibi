const n=20000000;const c=[];for(let i=0;i<=n;i++)c.push(false);let k=0;for(let i=2;i<=n;i++){if(!c[i]){k++;for(let j=i*i;j<=n;j+=i)c[j]=true}}console.log(k)
