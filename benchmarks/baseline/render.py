# Renders generated tables into the baseline findings docs. Every number in a generated block comes from
# a TSV written by a script in benchmarks/baseline/. Blocks in a doc look like:
#   <!-- BEGIN GENERATED: <name> -->  ... <!-- END GENERATED: <name> -->
# Usage: render.py   (rewrites the blocks in docs/plans/baseline-inventory.md and docs/plans/baseline-benchmarks.md)
import csv, os, re, sys

here = os.path.dirname(os.path.abspath(__file__))
root = os.path.abspath(os.path.join(here, "..", ".."))

def table(path, cols=None, where=None):
    with open(os.path.join(here, path)) as f:
        rows = list(csv.DictReader(f, delimiter="\t"))
    if where:
        rows = [r for r in rows if where(r)]
    cols = cols or list(rows[0].keys())
    out = ["| " + " | ".join(cols) + " |", "|" + "---|" * len(cols)]
    out += ["| " + " | ".join(r[c] for c in cols) + " |" for r in rows]
    return "\n".join(out)

def inventory_summary():
    rows = list(csv.DictReader(open(os.path.join(here, "inventory-summary.tsv")), delimiter="\t"))
    rows.sort(key=lambda r: (r["repo"], r["class"], r["kind"]))
    return table_from(rows, ["repo", "class", "kind", "lines"])

def table_from(rows, cols):
    out = ["| " + " | ".join(cols) + " |", "|" + "---|" * len(cols)]
    out += ["| " + " | ".join(r[c] for c in cols) + " |" for r in rows]
    return "\n".join(out)

def public_api_crates():
    rows = [r for r in csv.DictReader(open(os.path.join(here, "public-api-crates.tsv")), delimiter="\t")]
    return table_from(rows, ["repo", "crate", "status", "public_items", "tokio_items"])

def public_api_items():
    rows = list(csv.DictReader(open(os.path.join(here, "public-api-tokio.tsv")), delimiter="\t"))
    return table_from(rows, ["repo", "crate", "item", "item_kind", "tokio_path"])

def depgraph_sets():
    rows = list(csv.DictReader(open(os.path.join(here, "depgraph-sets.tsv")), delimiter="\t"))
    return table_from(rows, ["set", "packages", "tokio_features", "tokio_direct_dependents", "workspace_crates"])

def devgraph_sets():
    rows = list(csv.DictReader(open(os.path.join(here, "devgraph-sets.tsv")), delimiter="\t"))
    cols = ["set", "normal_packages", "dev_only_packages", "tokio_features_added_by_dev", "tokio_dependents_added_by_dev", "published_server_0_3_in_dev_graph"]
    return table_from(rows, cols)

def pins():
    rows = list(csv.DictReader(open(os.path.join(here, "pins.tsv")), delimiter="\t"))
    return table_from(rows, ["repo", "source_head", "head_date", "evidence_commit", "vs_evidence", "lock"])

def env():
    rows = list(csv.DictReader(open(os.path.join(here, "env.tsv")), delimiter="\t"))
    return table_from(rows, ["key", "value"])

def audit():
    rows = list(csv.DictReader(open(os.path.join(here, "audit.tsv")), delimiter="\t"))
    sets = list(dict.fromkeys(r["set"] for r in rows))
    crates = list(dict.fromkeys(r["crate"] for r in rows))
    lut = {(r["set"], r["crate"]): r["version"] for r in rows}
    out = ["| crate | " + " | ".join(sets) + " |", "|" + "---|" * (len(sets) + 1)]
    out += ["| " + c + " | " + " | ".join(lut[(s, c)] for s in sets) + " |" for c in crates]
    return "\n".join(out)

def micro():
    return table(os.path.join("micro-summary.tsv"))

def evidence_check():
    rows = list(csv.DictReader(open(os.path.join(here, "evidence-check.tsv")), delimiter="\t"))
    return table_from(rows, ["repo", "scope", "counted", "claimed", "match"])

def median_across_runs(path, keys, values):
    import statistics
    from collections import defaultdict
    rows = list(csv.DictReader(open(os.path.join(here, path)), delimiter="\t"))
    groups = defaultdict(list)
    for r in rows:
        groups[tuple(r[k] for k in keys)].append(r)
    out = []
    for g, rs in groups.items():
        row = dict(zip(keys, g))
        row["runs"] = str(len(rs))
        for v in values:
            vals = [float(r[v]) for r in rs]
            row[v + " (median)"] = f"{statistics.median(vals):.4g}"
            row[v + " (min-max)"] = f"{min(vals):.4g}-{max(vals):.4g}"
        out.append(row)
    return out

def framework_summary():
    rows = median_across_runs("framework-samples.tsv", ["flavour", "server", "endpoint"], ["rps", "p50_ms", "p99_ms"])
    cols = ["flavour", "server", "endpoint", "runs", "rps (median)", "rps (min-max)", "p50_ms (median)", "p99_ms (median)", "p99_ms (min-max)"]
    return table_from(rows, cols)

def lambda_summary():
    rows = median_across_runs("lambda-samples.tsv", ["server", "endpoint"], ["first_invocation_ms", "rps", "p50_ms", "p99_ms"])
    cols = ["server", "endpoint", "runs", "first_invocation_ms (median)", "rps (median)", "rps (min-max)", "p50_ms (median)", "p99_ms (median)"]
    return table_from(rows, cols)

BLOCKS = {
    "framework-summary": framework_summary,
    "lambda-summary": lambda_summary,
    "evidence-check": evidence_check,
    "pins": pins,
    "env": env,
    "inventory-summary": inventory_summary,
    "depgraph-sets": depgraph_sets,
    "devgraph-sets": devgraph_sets,
    "audit": audit,
    "public-api-crates": public_api_crates,
    "public-api-items": public_api_items,
    "micro-summary": micro,
}

def fill(path):
    text = open(path).read()
    def repl(m):
        name = m.group(1)
        return f"<!-- BEGIN GENERATED: {name} -->\n{BLOCKS[name]()}\n<!-- END GENERATED: {name} -->"
    new = re.sub(r"<!-- BEGIN GENERATED: ([\w-]+) -->.*?<!-- END GENERATED: \1 -->", repl, text, flags=re.S)
    open(path, "w").write(new)
    print("rendered", os.path.relpath(path, root), file=sys.stderr)

if __name__ == "__main__":
    for doc in sys.argv[1:] or [os.path.join(root, "docs/plans/baseline-inventory.md"), os.path.join(root, "docs/plans/baseline-benchmarks.md")]:
        if os.path.exists(doc):
            fill(doc)
