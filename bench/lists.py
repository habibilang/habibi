xs=[]
for i in range(1000000): xs.append(i)
t=0
for x in xs: t+=x
for i in range(1000000): t+=xs[i]%3
print(t)
