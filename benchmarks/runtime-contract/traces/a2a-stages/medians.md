p99 µs, median of rounds

| Request | Arm | Plain | Probed | Plain / Tokio (paired) |
|---|---|---|---|---|
| send | slots | 656 | 698 | 1.60 |
| send | slots-busy32 | 435 | 460 | 1.04 |
| send | tokio-e7 | 426 | 415 | 1.00 |
| stream | slots | 750 | 800 | 2.06 |
| stream | slots-busy32 | 486 | 527 | 1.24 |
| stream | tokio-e7 | 396 | 374 | 1.00 |
| poll | slots | 622 | 662 | 1.68 |
| poll | slots-busy32 | 404 | 418 | 1.10 |
| poll | tokio-e7 | 365 | 323 | 1.00 |
| tool | slots | 1936 | 1978 | 1.17 |
| tool | slots-busy32 | 1772 | 1782 | 1.04 |
| tool | tokio-e7 | 1705 | 1692 | 1.00 |
| control | slots | 290 | 317 | 1.65 |
| control | slots-busy32 | 256 | 272 | 1.47 |
| control | tokio-e7 | 182 | 184 | 1.00 |
