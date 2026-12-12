import math
x=0.0
for i in range(5000000): x=x+math.sqrt(1.0+0.5*x)/3.0
print("%.4f"%x)
