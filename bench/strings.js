let s="";for(let i=0;i<20000;i++)s+="ab";let n=0;for(let i=0;i<300000;i++)n+=("x"+i).length;console.log(s.length,n)
