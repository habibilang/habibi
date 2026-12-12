m={}
for i in range(100000): m[i*7]=i
t=0
for i in range(100000): t+=m[i*7]
w={}
for i in range(20000): w["key"+str(i)]=i
for i in range(20000): t+=w["key"+str(i)]
print(t,len(m),len(w))
