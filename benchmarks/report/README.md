# Investigation report

Builds the performance investigation's document and page from the studies' result files, so that the studies' figures in either are not typed by hand (the first harness's figures and a published thread-per-core runtime's report are quoted in the text and say so).

```
benchmarks/report/render.sh [PAGE_HTML]   # writes docs/plans/performance-investigation.md, and the page if a path is given
```

- `build.py` reads the `.tsv` files under `benchmarks/runtime-contract`, `benchmarks/listen-control` and `benchmarks/concurrency`, computes every table, chart and figure, and fills `template_body.html` (the text) into `template_head.html` (the page's styling). It fails on a placeholder it cannot fill, and reads nothing outside the repository.
- `to_markdown.py` turns the page into the document, each chart replaced by the table of its values, between `doc_head.md` and `doc_tail.md`.

Editing the findings means editing `template_body.html`; the document and the page follow.
