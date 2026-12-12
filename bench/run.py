import subprocess,time,sys,os,json
H="../target/release/habibi"
names=sys.argv[1:] or ["fib","loop","floats","strings","lists","maps","sort"]
pyscale={"trees":1,"nbody":1,"sieve":1,"mandel":1,"words":1,"fib":1,"loop":10,"floats":10,"strings":1,"lists":10,"maps":10,"sort":10}
def t(cmd):
    best=1e9;out=""
    for _ in range(3):
        s=time.time();r=subprocess.run(cmd,capture_output=True,text=True);d=time.time()-s
        if r.returncode: return None,r.stderr[:200]
        best=min(best,d);out=r.stdout.strip()
    return best,out
res={}
for n in names:
    subprocess.run([H,"build",n+".hb","-o",n+".hb.bin"],capture_output=True)
    row={}
    row["habibi"]=t(["./"+n+".hb.bin"])
    if os.path.exists(n+".c") and not os.path.exists(n+".c.bin"): subprocess.run(["gcc","-O2",n+".c","-o",n+".c.bin","-lm"])
    if os.path.exists(n+".c.bin"): row["c"]=t(["./"+n+".c.bin"])
    row["node"]=t(["node",n+".js"])
    p=t(["python3",n+".py"]) if os.path.getsize(n+".py") else (None,"")
    if p[0]: row["python"]=(p[0]*pyscale[n],p[1])
    res[n]=row
    print(f"{n:8}"," ".join(f"{k}={v[0]:.2f}s" if v[0] else f"{k}=ERR" for k,v in row.items()),"| out:",row["habibi"][1][:40],flush=True)
json.dump(res,open("results.json","w"))
