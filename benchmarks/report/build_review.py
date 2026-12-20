#!/usr/bin/env python3
"""Writes the runtime abstraction review from its template and the studies' result files.

Usage: build_review.py <output.md>
"""
import re
import sys

import build

if __name__ == "__main__":
    n = build.numbers()
    text = open(build.HERE + "/review_template.md").read()
    for key, value in n.items():
        text = text.replace("{{" + key + "}}", str(value))
    missing = re.findall(r"\{\{[a-z_0-9]+\}\}", text)
    if missing:
        sys.exit(f"unfilled: {sorted(set(missing))}")
    open(sys.argv[1], "w").write(text)
    print("review:", sys.argv[1])
