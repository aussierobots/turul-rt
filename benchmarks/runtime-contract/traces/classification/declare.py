#!/usr/bin/env python3
"""`declare.py probe.tsv arms.json`: what each arm was given and said it runs with, for a campaign to declare.

Refuses an arm whose rows disagree with each other."""
import json
import sys

arms = {}
for line in open(sys.argv[1], encoding="utf-8"):
    row = dict(field.split("=", 1) for field in line.rstrip("\n").split("\t") if "=" in field)
    said = {"given": row["given"], "rt_settings": row["rt_settings"]}
    if arms.setdefault(row["server"], said) != said:
        sys.exit(f"{row['server']} says different things of itself on two loads")
json.dump(arms, open(sys.argv[2], "w", encoding="utf-8"), indent=1, sort_keys=True)
