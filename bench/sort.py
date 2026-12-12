xs=[];seed=12345
for i in range(200000):
    seed=(seed*1103515245+12345)%2147483648;xs.append(seed)
xs.sort();print(xs[0],xs[100000],xs[199999])
