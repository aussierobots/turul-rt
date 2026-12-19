# Renders the generated tables in docs/plans/runtime-contract.md from the TSV files beside this script.
# Blocks in the document look like:
#   <!-- BEGIN GENERATED: <name> -->  ... <!-- END GENERATED: <name> -->
# The block mechanism is the one in benchmarks/baseline/render.py; this file only supplies the tables.
# Usage: render_tables.py
import csv, os, sys

sys.dont_write_bytecode = True

here = os.path.dirname(os.path.abspath(__file__))
root = os.path.abspath(os.path.join(here, "..", ".."))
sys.path.insert(0, os.path.join(root, "benchmarks", "baseline"))
import render as blocks  # noqa: E402


def rows(name):
    with open(os.path.join(here, name)) as f:
        return list(csv.DictReader(f, delimiter="\t"))


def interval(row, prefix):
    return f"{row[prefix + '_ci95_low']} to {row[prefix + '_ci95_high']}"


def comparison():
    out = []
    for r in rows("comparison.tsv"):
        out.append({
            "workload": r["workload"], "flavour": r["flavour"], "unit": r["unit"],
            "baseline median": r["baseline_median"], "baseline 95% CI": interval(r, "baseline"),
            "contract median": r["contract_median"], "contract 95% CI": interval(r, "contract"),
            "ratio": r["ratio"], "intervals overlap": r["intervals_overlap"],
        })
    cols = list(out[0])
    return blocks.table_from(out, cols)


def allocations():
    out = [{"series": r["series"], "allocations per spawn and join": r["allocations_per_spawn"],
            "bytes per spawn and join": r["bytes_per_spawn"]} for r in rows("allocations.tsv")]
    return blocks.table_from(out, list(out[0]))


def env():
    return blocks.table_from(rows("env.tsv"), ["key", "value"])


blocks.BLOCKS.update({"contract-comparison": comparison, "contract-allocations": allocations, "contract-env": env})

if __name__ == "__main__":
    blocks.fill(os.path.join(root, "docs", "plans", "runtime-contract.md"))
