import collections, statistics as st
d = collections.defaultdict(dict)
for f in open("out/rows.tsv"):
    r, case, arm, load, p50, p99, p999, per_s, fail = f.rstrip("\n").split("\t")
    d[case, load, arm][int(r)] = (float(p50), float(p99), float(p999), int(fail))
A = ["handoff7-one", "handoff7-half", "slots7-one", "slots7-half", "native", "tokio-e7"]
rounds = sorted(set.intersection(*(set(v) for v in d.values())))
print("complete rounds", len(rounds), "failures", sum(x[3] for v in d.values() for x in v.values()))
for q, i in (("p50", 0), ("p99", 1)):
    print(f"== {q} us, median [min-max]", "case", "load", *A, sep="\t")
    for case, load in sorted({(k[0], k[1]) for k in d}):
        print(case, load, *(f"{st.median(v):.0f} [{min(v):.0f}-{max(v):.0f}]" for v in ([d[case, load, a][r][i] for r in rounds] for a in A)), sep="\t")
print("== half/one paired by round: median ratio [min-max] (rounds where half lower); half/e7 and one/e7 of medians")
for q, i in (("p50", 0), ("p99", 1)):
    for case, load in sorted({(k[0], k[1]) for k in d}):
        for s in ("handoff7", "slots7"):
            v = lambda a: [d[case, load, a][r][i] for r in rounds]
            one, half, e7 = v(s + "-one"), v(s + "-half"), v("tokio-e7")
            ratio = [h / o for h, o in zip(half, one)]
            print(q, case, load, s, f"{st.median(ratio):.3f} [{min(ratio):.2f}-{max(ratio):.2f}] ({sum(x<1 for x in ratio)}/{len(ratio)})",
                  f"medians half/one {st.median(half)/st.median(one):.3f}", f"half/e7 {st.median(half)/st.median(e7):.2f}", f"one/e7 {st.median(one)/st.median(e7):.2f}", sep="\t")
