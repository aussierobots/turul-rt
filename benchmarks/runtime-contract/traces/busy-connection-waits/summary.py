import statistics as st, sys
rows=[dict(kv.split("=",1) for kv in l.rstrip("\n").split("\t")) for l in open(sys.argv[1])]
def med(case,server,key):
    v=[float(r[key]) for r in rows if r["case"]==case and r["server"]==server and key in r and r[key]!="-"]
    return st.median(v) if v else None
def tot(case,server):
    out=[]
    for r in rows:
        if r["case"]==case and r["server"]==server:
            out.append(sum(float(v) for k,v in r.items() if k.endswith("_ok_per_s")))
    return st.median(out), len(out)
for case in sorted({r["case"] for r in rows}):
    keys=["probe_p50_us","probe_p99_us","control_p50_us","control_p99_us"]
    keys+=["call_p50_us","call_p99_us"] if case.startswith("mcp") else ["send_p50_us","send_p99_us","poll_p99_us","stream_p99_us"]
    keys+=["release_p99_us","server_cores"]
    print("==",case,"  ".join(["n","done/s"]+keys))
    for arm in ("native-default","native-mixed-compute","native-mixed-compute-2","tokio-default","tokio-inplace"):
        for s in ("","-fix"):
            d,n=tot(case,arm+s)
            print(f"{arm+s:28s} {n} {d:8.0f} "+" ".join(f"{med(case,arm+s,k):.0f}" if k!="server_cores" else f"{med(case,arm+s,k):.2f}" for k in keys))
    bad=sum(float(v) for r in rows if r["case"]==case for k,v in r.items() if k.endswith(("_bad","_unanswered","stranded","leaked","cancel_failures")))
    print("failures/unanswered/stranded",bad)
