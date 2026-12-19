# ADR-001 M0a public-API tokio report: reads one rustdoc JSON file and lists the public items of
# the local crate whose signatures reference a tokio path (directly by id, or by `tokio::` text).
# Usage: public_api_tokio.py <rustdoc.json> <repo> <crate>
# Prints TSV rows: repo, crate, item, item_kind, tokio_path ; then a summary row to stderr.
import json, re, sys

path, repo, crate = sys.argv[1], sys.argv[2], sys.argv[3]
doc = json.load(open(path))
paths = doc.get("paths", {})
tokio_ids = {str(k): "::".join(v["path"]) for k, v in paths.items() if v.get("path") and v["path"][0] == "tokio"}
index = doc.get("index", {})
text_re = re.compile(r"tokio::[A-Za-z_:]+")

public = hits = 0
for item in index.values():
    if item.get("crate_id") != 0 or item.get("visibility") != "public":
        continue
    public += 1
    inner = item.get("inner", {})
    kind = next(iter(inner)) if isinstance(inner, dict) and inner else "?"
    blob = json.dumps(inner)
    found = None
    for m in re.finditer(r'"id":\s*(\d+)', blob):
        if m.group(1) in tokio_ids:
            found = tokio_ids[m.group(1)]
            break
    if found is None:
        t = text_re.search(blob)
        if t:
            found = t.group(0)
    if found:
        hits += 1
        print(f"{repo}\t{crate}\t{item.get('name') or '(impl)'}\t{kind}\t{found}")
print(f"{repo}\t{crate}\tSUMMARY\tpublic_items={public}\ttokio_items={hits}", file=sys.stderr)
