#!/usr/bin/env python3
"""Builds the review page for the executor and scheduling proposal from the result files.

Usage: build_proposal.py <output.html>
"""
import re
import sys

import build

HERE = build.HERE


def evidence_table(n):
    def row(label, short):
        cells = "".join(f'<td class="n">{n[f"{short}_{k}"]} <span class="note">({n[f"{short}_{k}_lo"]} to {n[f"{short}_{k}_hi"]})</span></td>'
                        for k in ("out", "in", "p4", "y", "pp"))
        return f"<tr><td>{label}</td>{cells}</tr>"

    rows = [
        row("Native backend on <code>async-executor</code> (today)", "today"),
        row("Native backend on the first-party executor", "int"),
        row("Turul tokio backend", "tt"),
        row("Plain tokio", "pt"),
    ]
    return ('<div class="frame"><table><thead><tr><th>Nanoseconds per task (95% interval of the median)</th><th class="n">Outside, 6 workers</th>'
            '<th class="n">On a worker, 6</th><th class="n">Four producers, 6</th><th class="n">Yields, 12</th><th class="n">Message pairs, 12</th></tr></thead><tbody>'
            + "".join(rows) + "</tbody></table></div>")


if __name__ == "__main__":
    n = build.numbers()
    n["p4_note"] = (f"The first connection cost {n['abl_mutex_4']} ns with four producers: every spawn took a mutex to reach the executor. "
                    f"Removing it gives {n['abl_count_4']} ns, borrowing the executor {n['abl_neither_4']}, against {n['abl_alone_4']} for the executor alone. "
                    f"At eight producers {n['abl_mutex_8']}, {n['abl_count_8']} and {n['abl_neither_8']} ns. Of the {n['abl_over_neither_4']} ns that remain, {n['lay_handle_4']} are the runtime handle cloned into each task; eight extra virtual calls on every spawn cost no measured time.")
    n["loom_note"] = "The idle-worker protocol has a loom model; the reactor wake-ups of HTTP and event streams do not use the local queues, and nothing there is measured (ADR-009 D7)."
    head = open(HERE + "/template_head.html").read()
    head = re.sub(r"<title>.*?</title>", "<title>One runtime, one contract, selectable scheduling</title>", head, count=1)
    head = re.sub(r'<meta name="claude:search"[^>]*>', '<meta name="claude:search" content="Proposal for review: a first-party safe-Rust executor for the Turul native backend with scheduling policy chosen at runtime construction, the evidence, the configuration surface and the decisions needed.">', head, count=1)
    page = head + open(HERE + "/proposal_body.html").read()
    page = build.fill(page, {"evidence-table": evidence_table(n)})
    for key, value in n.items():
        page = page.replace("{{" + key + "}}", str(value))
    missing = re.findall(r"\{\{[a-z_0-9]+\}\}", page)
    if missing:
        sys.exit(f"unfilled: {sorted(set(missing))}")
    open(sys.argv[1], "w").write(page)
    print("page:", sys.argv[1])
