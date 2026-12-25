import sys,glob,os,re,collections
def pct(v,q): return v[min(len(v)-1,int(q*len(v)))]
for root in sys.argv[1:]:
    g=collections.defaultdict(lambda:[[],[]])
    for f in glob.glob(root+'/**/*epoll.tsv',recursive=True):
        name=os.path.basename(f)
        m=re.match(r'(?:(a2a-live-100k|combined-100k)\.)?(\d+)\.(.+?)\.(probe|measured)\.epoll',name)
        if not m: continue
        key=(m[1] or 'a2a-live-100k?',m[3],m[4])
        rows=[l.split('\t') for l in open(f).read().splitlines()[1:]]
        if not rows: continue
        ins=[int(r[1]) for r in rows]; lo=min(ins)+3e9; hi=max(ins)-1e9
        for r in rows:
            if lo<=int(r[1])<=hi:
                g[key][0 if int(r[4])==0 else 1].append(int(r[3]) if int(r[3])>0 else 0)
    print('##',root)
    print('case\tserver\tkind\tpoll\tcalls\tmean\tp50\tp90\tp99\tp999\tmax\t%calls>8\t%calls>32\t%events_beyond8\t%events_beyond32\tshare_of_events')
    for key,(z,b) in sorted(g.items()):
        tot=sum(z)+sum(b)
        for label,v in (('busy',z),('blocking',b)):
            if not v: continue
            v.sort(); s=sum(v) or 1
            print(*key,label,len(v),f'{s/len(v):.2f}',pct(v,.5),pct(v,.9),pct(v,.99),pct(v,.999),v[-1],
              f'{100*sum(x>8 for x in v)/len(v):.2f}',f'{100*sum(x>32 for x in v)/len(v):.2f}',
              f'{100*sum(max(0,x-8) for x in v)/s:.1f}',f'{100*sum(max(0,x-32) for x in v)/s:.1f}',f'{100*sum(v)/tot:.1f}',sep='\t')
