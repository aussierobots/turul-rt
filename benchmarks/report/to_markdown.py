#!/usr/bin/env python3
"""Turns the built report page into the investigation document: the page's text and tables, with each chart replaced by the table of its
values, between doc_head.md and doc_tail.md. Usage: to_markdown.py PAGE_HTML OUTPUT_MD."""
import html, os, re, sys

HERE = os.path.dirname(os.path.abspath(__file__))
src = open(sys.argv[1]).read()
body = src[src.index("<main>") + 6:src.index("</main>")]
body = re.sub(r"<svg.*?</svg>", "", body, flags=re.S)
body = re.sub(r"<figure>.*?</figure>", "", body, flags=re.S)
body = re.sub(r'<ul class="legend">.*?</ul>', "", body, flags=re.S)
body = re.sub(r"<details><summary>.*?</summary>(.*?)</details>", r"\1", body, flags=re.S)
body = re.sub(r'<p class="meta">.*?</p>', "", body, flags=re.S)
body = re.sub(r'<span class="conf">(.*?)</span>', r"*(\1)*", body, flags=re.S)


def inline(text):
    text = re.sub(r"<strong>(.*?)</strong>", r"**\1**", text, flags=re.S)
    text = re.sub(r"<code>(.*?)</code>", r"`\1`", text, flags=re.S)
    text = re.sub(r"<span[^>]*>(.*?)</span>", r"\1", text, flags=re.S)
    text = re.sub(r"<[^>]+>", "", text)
    return html.unescape(re.sub(r"\s+", " ", text)).strip()


def table(match):
    rows = re.findall(r"<tr>(.*?)</tr>", match.group(0), flags=re.S)
    lines = []
    for index, row in enumerate(rows):
        cells = [inline(c).replace("|", "\\|") for c in re.findall(r"<t[hd][^>]*>(.*?)</t[hd]>", row, flags=re.S)]
        lines.append("| " + " | ".join(cells) + " |")
        if index == 0:
            lines.append("| " + " | ".join("---" for _ in cells) + " |")
    return "\n\n" + "\n".join(lines) + "\n\n"


body = re.sub(r'<div class="frame"><table>.*?</table></div>', table, body, flags=re.S)
body = re.sub(r"<h1>(.*?)</h1>", lambda m: f"\n\n# {inline(m.group(1))}\n\n", body, flags=re.S)
body = re.sub(r"<h2>(.*?)</h2>", lambda m: f"\n\n## {inline(m.group(1))}\n\n", body, flags=re.S)
body = re.sub(r"<h3>(.*?)</h3>", lambda m: f"\n\n### {inline(m.group(1))}\n\n", body, flags=re.S)
counter = {"n": 0}


def ordered(match):
    counter["n"] = 0
    return match.group(0)


body = re.sub(r"<li>(.*?)</li>", lambda m: f"\n- {inline(m.group(1))}", body, flags=re.S)
body = re.sub(r"<p[^>]*>(.*?)</p>", lambda m: f"\n\n{inline(m.group(1))}\n\n", body, flags=re.S)
body = re.sub(r"</?(ol|ul|div|section|header|summary|details|figure)[^>]*>", "\n", body)
body = re.sub(r"[ \t]+\n", "\n", body)
body = re.sub(r"\n- ", "\n- ", body)
body = re.sub(r"\n{3,}", "\n\n", body)
body = re.sub(r"(\n- [^\n]*)\n\n(?=- )", r"\1\n", body).strip() + "\n"
title, rest = body.split("\n", 1)
document = title + "\n\n" + open(HERE + "/doc_head.md").read() + rest.strip() + "\n" + open(HERE + "/doc_tail.md").read()
open(sys.argv[2], "w").write(document)
