function build(d){return d==0?{l:null,r:null}:{l:build(d-1),r:build(d-1)}}
function check(n){let c=1;if(n.l)c+=check(n.l);if(n.r)c+=check(n.r);return c}
let t=0;for(let i=0;i<20;i++)t+=check(build(18));console.log(t)
