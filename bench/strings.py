s=""
for i in range(20000): s+="ab"
n=0
for i in range(300000): n+=len("x"+str(i))
print(len(s),n)
