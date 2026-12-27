import csv, statistics, random, pathlib, sys
here = pathlib.Path(__file__).parent
echo = list(csv.DictReader(open(here / 'echo.tsv'), delimiter='\t'))
def boot(xs):
    r = random.Random(1)
    s = sorted(statistics.median(r.choices(xs, k=len(xs))) for _ in range(10000))
    return statistics.median(xs), s[249], s[9749]
print('echo: ratio run by run, median and 95% bootstrap interval')
for rate in ('50000', '100000'):
    rows = {(r['series'], r['run']): r for r in echo if r['load'] == rate}
    runs = sorted({k[1] for k in rows})
    cpu = lambda s, n: float(rows[s, n]['user_us']) + float(rows[s, n]['system_us'])
    for a, b in (('tuned', 'native'), ('tuned', 'tokio'), ('tuned', 'tokio-e7'), ('native', 'tokio')):
        m, lo, hi = boot([cpu(a, n) / cpu(b, n) for n in runs])
        print(f'  {rate:>6} {a}/{b}: cpu {m:.3f} [{lo:.3f}, {hi:.3f}]')
    for s in ('native', 'tuned', 'tokio', 'tokio-e7'):
        print(f'    {s:10} cpu {statistics.median(cpu(s, n) for n in runs):.2f} us, p99 {statistics.median(float(rows[s, n]["p99_us"]) for n in runs):.0f} us')
msg = list(csv.DictReader(open(here / 'messages.tsv'), delimiter='\t'))
print('messages: ns a message (median), lower is better')
cells = {}
for r in msg:
    cells.setdefault((int(r['workers']), r['link'], int(r['pairs'])), {})[r['series']] = r
for k, v in sorted(cells.items()):
    print(f'  {k[0]:>2}w {k[1]:13} {k[2]:>2}p ' + ' '.join(f'{s}={float(v[s]["ns_per_message"]):.0f}' for s in ('plain-tokio', 'turul-tokio', 'native', 'tuned') if s in v)
          + (f'  tuned/native={float(v["tuned"]["ns_per_message"])/float(v["native"]["ns_per_message"]):.2f}' if 'tuned' in v else ''))
