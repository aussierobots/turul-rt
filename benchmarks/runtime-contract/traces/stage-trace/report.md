# Stage trace, native against Tokio over HTTP, oats, 2026-12-25

turul-rt 891b9e2, turul-http 1c0eff6, scratch clones, nothing committed. Tokio built with `tuning`. Unpinned, 5 rounds, order reversed every other round. Each server each round: untouched with oha for every load; untouched with a stamped generator for control (500/s) and poll; instrumented (probe + epoll_wait shim) with the stamped generator. 0 oha failures and 0 failed live runs.

## Headline
- INFERRED (the instrumentation fails the validity rule, see below): the largest part of the default's p50 excess over e7 is send->epoll_return, a request waiting in the socket until some thread looks. Near p50, default minus e7, send->epoll_return against wake->poll: a2a-live poll +44 / +13 us, combined poll +112 / +19, combined control +131 / +92 (just over half there). a2a-live control has no p50 excess. The time is before the call: native's p50 send to epoll_wait entry is 27 us and inside the call 2.7 (e7 8 and 1.7; one round's sample, about 97% of calls entered after the send). The default makes about 8k blocking and 170 to 790 zero-timeout epoll_wait calls a second on a2a-live/combined; e7 about 5.5k and 26k to 29k; turn7 has 23k to 28k zero-timeout calls and most of the stage goes.
- After short turns: a2a-live poll p50 is 2 to 6 us above e7 in total. combined control p50 stays higher with tasks:7 (near-median requests: wake->poll 25.6 vs 1.3, send->epoll_return 37 vs 22); slots50 is within a few us of e7.
- Short turns costing p99: not seen on control or a2a-live poll (a2a-live control p99, stamped and untouched: default 330, turn7 274, slots50 246, Tokio 233, e7 179; poll 369, 373, 343, 339, 303). It IS seen elsewhere in the untouched oha runs, default against turn7: a2a-live send 428 vs 463 and stream 432 vs 473; combined tool 3600 vs 4492, stream 1651 vs 1890, progress 1638 vs 1935.
- turn7 against e7, requests near p99 (p98.5 to p99.5) on a2a-live: the control excess is in wake->poll (about 290 vs 213 us); poll differs little (361 vs 339).
- On combined, median p99 is far worse on Tokio than on native: control and poll about 7.6 to 7.9 ms against 1 to 1.2 under the stamped generator, about 6.3 ms for e7 under oha, mostly send->epoll_return and wake->poll. e7 is unstable there (oha control 1.05 to 9.3 ms, so at least one round was at native's level), and slots50 had a bad stamped round (12 ms).
- Queue placement: at p50, tasks ahead on the polling thread differ little on a2a-live. At p99 on a2a-live control turn7 has more than e7 (57 vs 36 on the polling thread, 170 vs 112 on all), in the same cell as its wake->poll excess, so queueing there is consistent with it; poll p99 is 74 vs 68. On combined control turn7 has more at p50 (2 vs 0). Proxies under a perturbing probe.

## Validity
The rule covers control p50 and poll p99: a move from stamped-untouched to instrumented larger than a tenth of the native to e7 difference. It fails for control p50 on both loads and a2a-live poll p99; combined poll p99 is within it. Outside the rule, also failing: a2a-live poll p50 (moves native +34, e7 +14, against a gap of 23: the move on native exceeds the gap, and the first headline rests on this load), combined poll p50 (+92, +46; gap 117) and a2a-live control p99 (+80, +74; gap 151). Also within a tenth: combined control p99. a2a-live control p50 is level (14 to 17 us) on every server.
The stamped generator sleeps on a 1 ms timer, so its arrivals are bunched (scheduled to sent is about 1.1 to 1.7 ms at p50 on every server). The gap under it is smaller than under oha but has the same sign: a2a-live poll p50 default/e7 oha 96/67, stamped 62/39; combined control p50 oha 202/31, stamped 160/26.

## Notes on the analysis
- send->poll is the chain for a wake before the send, or during the task's own poll (the probe clears those). It is 26% of native's near-p99 combined poll requests, so that breakdown is partly unattributed.
- Native's near-p99 combined rows are skewed by at least one outlier round (instrumented control p99 1.2 to 6.8 ms; pooled 4.8 ms). Do not read its 2.2 to 2.5 ms wake->poll as typical.
- send->epoll_return includes the client's own time from stamp to completed write.
- Rows are joined on the send time across loads; about 0.5% of stamps in a sample are duplicates.

## Proxies
Stolen: polled on a different worker from the one that woke it (non-worker wakes counted apart; none seen). Tasks ahead: polls started between wake and poll, on the polling thread and on all threads; ready_at_wake is tasks woken and unpolled anywhere. Reactor: epoll_wait through an LD_PRELOAD shim, seen firing for every server; async-io's thread is unseen; zero-timeout calls are counted apart. Unstamped loads (send, stream, tool) have per-task figures only.

## Client latency, us: case load server mode; p50 and p99 from send, then from schedule; median over runs [min-max]
```
a2a-live-100k	control	native	probe	16 [14-17]	410 [377-442]	1489 [1438-1494]	2124 [2067-2219]	n=5 rows=15000
a2a-live-100k	control	native	stamped	15 [13-17]	330 [290-346]	1399 [1152-1459]	2055 [1794-2102]	n=5 rows=15000
a2a-live-100k	control	slots50	probe	16 [15-18]	336 [312-351]	1436 [1413-1459]	1971 [1962-1975]	n=5 rows=15000
a2a-live-100k	control	slots50	stamped	14 [13-15]	246 [228-279]	1432 [1410-1444]	1953 [1933-2020]	n=5 rows=15000
a2a-live-100k	control	tokio	probe	16 [15-19]	296 [272-334]	1436 [1377-1453]	1984 [1967-2079]	n=5 rows=15000
a2a-live-100k	control	tokio	stamped	15 [14-16]	233 [199-252]	1415 [1310-1432]	1952 [1820-2030]	n=5 rows=15000
a2a-live-100k	control	tokio-e7	probe	15 [13-16]	253 [213-265]	1423 [1406-1427]	1932 [1916-1943]	n=5 rows=15000
a2a-live-100k	control	tokio-e7	stamped	14 [13-14]	179 [161-201]	1431 [1407-1446]	1921 [1906-1960]	n=5 rows=15000
a2a-live-100k	control	turn7	probe	14 [13-15]	329 [311-335]	1438 [1424-1457]	2015 [1949-2073]	n=5 rows=15000
a2a-live-100k	control	turn7	stamped	14 [12-15]	274 [267-290]	1392 [1376-1449]	1909 [1901-2021]	n=5 rows=15000
a2a-live-100k	poll	native	probe	96 [73-169]	444 [402-490]	1132 [1122-1168]	2115 [2080-2132]	n=5 rows=928140
a2a-live-100k	poll	native	stamped	62 [46-104]	369 [338-401]	1107 [1084-1144]	2053 [2037-2112]	n=5 rows=928140
a2a-live-100k	poll	slots50	probe	58 [56-63]	452 [423-504]	1094 [1091-1124]	2085 [2056-2152]	n=5 rows=928140
a2a-live-100k	poll	slots50	stamped	43 [41-45]	343 [319-357]	1089 [1079-1091]	2030 [2021-2035]	n=5 rows=928140
a2a-live-100k	poll	tokio	probe	65 [46-70]	447 [358-457]	1102 [1083-1103]	2062 [2018-2067]	n=5 rows=928140
a2a-live-100k	poll	tokio	stamped	42 [40-50]	339 [292-355]	1087 [1073-1094]	2023 [2012-2043]	n=5 rows=928140
a2a-live-100k	poll	tokio-e7	probe	53 [47-59]	416 [356-456]	1096 [1084-1104]	2057 [2034-2085]	n=5 rows=928140
a2a-live-100k	poll	tokio-e7	stamped	39 [37-43]	303 [295-332]	1076 [1066-1080]	2011 [2001-2024]	n=5 rows=928140
a2a-live-100k	poll	turn7	probe	56 [49-60]	435 [403-483]	1091 [1081-1112]	2067 [2034-2114]	n=5 rows=928140
a2a-live-100k	poll	turn7	stamped	42 [39-45]	373 [346-391]	1084 [1079-1091]	2032 [2024-2043]	n=5 rows=928140
combined-100k	control	native	probe	257 [235-296]	1689 [1201-6761]	1674 [1596-1751]	3008 [2719-8391]	n=5 rows=15000
combined-100k	control	native	stamped	160 [147-182]	1156 [912-2548]	1544 [962-1581]	2630 [2075-3258]	n=5 rows=15000
combined-100k	control	slots50	probe	37 [33-40]	1224 [1096-1512]	1465 [1422-1539]	2646 [2549-2947]	n=5 rows=15000
combined-100k	control	slots50	stamped	28 [27-33]	948 [871-12702]	1407 [1354-1510]	2325 [2318-61210]	n=5 rows=15000
combined-100k	control	tokio	probe	140 [123-151]	7848 [6547-8103]	1568 [1538-1615]	9431 [7932-9549]	n=5 rows=15000
combined-100k	control	tokio	stamped	85 [64-88]	7608 [4781-8239]	1473 [1427-1534]	8943 [6251-9754]	n=5 rows=15000
combined-100k	control	tokio-e7	probe	33 [30-36]	7858 [5963-8064]	1441 [1267-1501]	9359 [7098-9532]	n=5 rows=15000
combined-100k	control	tokio-e7	stamped	26 [24-30]	7576 [6554-8145]	1474 [1429-1481]	9074 [7972-9592]	n=5 rows=15000
combined-100k	control	turn7	probe	69 [61-83]	1493 [1317-1983]	1522 [1451-1596]	2861 [2821-3885]	n=5 rows=15000
combined-100k	control	turn7	stamped	47 [42-50]	1109 [1080-1185]	1476 [1440-1514]	2594 [2574-2645]	n=5 rows=15000
combined-100k	poll	native	probe	345 [180-394]	1797 [1163-7030]	1364 [1262-1446]	2896 [2546-10258]	n=5 rows=465000
combined-100k	poll	native	stamped	253 [100-272]	1173 [971-2416]	1259 [1202-1302]	2462 [2331-3361]	n=5 rows=465000
combined-100k	poll	slots50	probe	155 [58-164]	1508 [1294-3355]	1237 [1172-1253]	2741 [2645-28082]	n=5 rows=465000
combined-100k	poll	slots50	stamped	110 [45-127]	1162 [1118-11880]	1207 [1132-1253]	2521 [2494-98573]	n=5 rows=465000
combined-100k	poll	tokio	probe	244 [226-261]	7849 [6772-8439]	1290 [1257-1341]	9462 [8499-9995]	n=5 rows=465000
combined-100k	poll	tokio	stamped	192 [171-205]	7767 [4877-8233]	1256 [1203-1287]	9070 [6376-9599]	n=5 rows=465000
combined-100k	poll	tokio-e7	probe	182 [160-196]	7909 [6341-8258]	1272 [1198-1286]	9305 [7930-9581]	n=5 rows=465000
combined-100k	poll	tokio-e7	stamped	136 [119-149]	7856 [6608-8319]	1214 [1176-1248]	9197 [8009-9590]	n=5 rows=465000
combined-100k	poll	turn7	probe	159 [141-179]	1476 [1406-1992]	1242 [1214-1258]	2711 [2610-11840]	n=5 rows=465000
combined-100k	poll	turn7	stamped	121 [110-129]	1215 [1177-1357]	1185 [1170-1227]	2501 [2464-2616]	n=5 rows=465000
```

## Untouched servers, oha: case load server; p50; p99 (median [min-max])
```
a2a-live-100k	control	native	19 [19-20]	314 [291-326]
a2a-live-100k	control	slots50	19 [19-19]	232 [218-271]
a2a-live-100k	control	tokio	20 [19-20]	251 [222-254]
a2a-live-100k	control	tokio-e7	19 [18-19]	202 [190-215]
a2a-live-100k	control	turn7	19 [18-20]	265 [262-296]
a2a-live-100k	poll	native	96 [87-98]	428 [403-435]
a2a-live-100k	poll	slots50	71 [68-76]	402 [362-443]
a2a-live-100k	poll	tokio	81 [70-82]	394 [364-423]
a2a-live-100k	poll	tokio-e7	67 [64-70]	366 [342-403]
a2a-live-100k	poll	turn7	70 [65-78]	404 [379-468]
a2a-live-100k	send	native	140 [138-143]	428 [408-434]
a2a-live-100k	send	slots50	131 [129-138]	448 [428-496]
a2a-live-100k	send	tokio	139 [128-142]	454 [413-477]
a2a-live-100k	send	tokio-e7	132 [128-137]	467 [446-480]
a2a-live-100k	send	turn7	138 [134-148]	463 [440-530]
a2a-live-100k	stream	native	89 [75-129]	432 [415-457]
a2a-live-100k	stream	slots50	57 [54-58]	466 [423-536]
a2a-live-100k	stream	tokio	62 [55-64]	418 [391-437]
a2a-live-100k	stream	tokio-e7	59 [54-60]	451 [428-501]
a2a-live-100k	stream	turn7	58 [56-66]	473 [451-564]
a2a-live-100k	tool	native	1531 [1529-1532]	1781 [1753-1830]
a2a-live-100k	tool	slots50	1533 [1530-1544]	1804 [1783-1867]
a2a-live-100k	tool	tokio	1543 [1523-1548]	1739 [1687-1787]
a2a-live-100k	tool	tokio-e7	1532 [1527-1539]	1760 [1739-1843]
a2a-live-100k	tool	turn7	1530 [1528-1550]	1778 [1729-1861]
combined-100k	busy	native	7638 [7601-7687]	8277 [8132-8325]
combined-100k	busy	slots50	7574 [7566-7583]	8316 [8198-8526]
combined-100k	busy	tokio	7608 [7570-7624]	8768 [8419-9166]
combined-100k	busy	tokio-e7	7568 [7539-7589]	8289 [8119-8479]
combined-100k	busy	turn7	7582 [7568-7611]	8501 [8284-9089]
combined-100k	call	native	331 [304-343]	1218 [951-1370]
combined-100k	call	slots50	271 [257-272]	1143 [1123-1214]
combined-100k	call	tokio	341 [305-355]	8113 [7477-8716]
combined-100k	call	tokio-e7	296 [268-370]	6612 [1522-9224]
combined-100k	call	turn7	281 [268-297]	1239 [1161-1443]
combined-100k	control	native	202 [181-221]	1114 [844-1229]
combined-100k	control	slots50	36 [33-39]	931 [849-990]
combined-100k	control	tokio	101 [89-117]	7706 [6713-8174]
combined-100k	control	tokio-e7	31 [30-40]	6291 [1051-9319]
combined-100k	control	turn7	53 [49-66]	1122 [1063-1357]
combined-100k	list	native	314 [284-320]	1231 [1003-1352]
combined-100k	list	slots50	307 [304-320]	1285 [1174-1328]
combined-100k	list	tokio	354 [338-402]	7603 [6916-8424]
combined-100k	list	tokio-e7	348 [339-445]	6082 [1673-8924]
combined-100k	list	turn7	327 [320-342]	1367 [1258-1454]
combined-100k	notify	native	326 [283-337]	1248 [963-1410]
combined-100k	notify	slots50	139 [130-159]	1203 [1153-1382]
combined-100k	notify	tokio	228 [204-272]	7467 [6197-8237]
combined-100k	notify	tokio-e7	147 [134-210]	5960 [1510-8919]
combined-100k	notify	turn7	145 [138-160]	1321 [1191-1393]
combined-100k	poll	native	317 [276-326]	1232 [961-1392]
combined-100k	poll	slots50	130 [123-139]	1162 [1126-1235]
combined-100k	poll	tokio	225 [196-238]	7837 [7193-8254]
combined-100k	poll	tokio-e7	146 [129-199]	6308 [1404-9182]
combined-100k	poll	turn7	136 [126-144]	1240 [1199-1451]
combined-100k	progress	native	339 [301-343]	1638 [1257-1964]
combined-100k	progress	slots50	161 [153-188]	1727 [1574-1811]
combined-100k	progress	tokio	281 [234-310]	10804 [9665-12053]
combined-100k	progress	tokio-e7	193 [163-321]	9462 [2072-12727]
combined-100k	progress	turn7	167 [164-208]	1935 [1808-2178]
combined-100k	send	native	369 [295-391]	1250 [1014-1412]
combined-100k	send	slots50	198 [184-205]	1220 [1138-1348]
combined-100k	send	tokio	264 [230-311]	7757 [6943-8405]
combined-100k	send	tokio-e7	202 [196-286]	5964 [1583-8881]
combined-100k	send	turn7	204 [177-217]	1307 [1221-1391]
combined-100k	stream	native	344 [309-357]	1651 [1341-2014]
combined-100k	stream	slots50	164 [152-182]	1731 [1690-1779]
combined-100k	stream	tokio	280 [246-323]	10782 [9998-11947]
combined-100k	stream	tokio-e7	178 [163-296]	9068 [1983-12798]
combined-100k	stream	turn7	170 [161-178]	1890 [1784-2160]
combined-100k	tool	native	1764 [1745-1782]	3600 [2585-3967]
combined-100k	tool	slots50	1762 [1724-1791]	3893 [3376-3979]
combined-100k	tool	tokio	1651 [1619-1673]	19877 [18444-21264]
combined-100k	tool	tokio-e7	1770 [1737-1946]	19769 [5987-22163]
combined-100k	tool	turn7	1766 [1717-1770]	4492 [4058-5599]
```

## Stages, all joined requests of the instrumented runs (stage percentiles do not add)

a2a-live-100k control, p50 / p99 (us; # rows are counts)

| stage | native | turn7 | slots50 | tokio | tokio-e7 |
| --- | --- | --- | --- | --- | --- |
| send->epoll_return | 5.2 / 295.8 | 4.6 / 56.9 | 5.2 / 60.7 | 5.2 / 175.1 | 4.6 / 54.1 |
| epoll_return->wake | 0.3 / 19.6 | 0.3 / 9.2 | 0.3 / 11.4 | 0.1 / 8.3 | 0.1 / 4.1 |
| wake->poll | 0.5 / 266.8 | 0.5 / 282.9 | 0.9 / 259.0 | 0.4 / 189.5 | 0.4 / 198.8 |
| poll->read | 1.0 / 2.0 | 0.9 / 2.0 | 1.0 / 2.0 | 1.0 / 2.0 | 1.0 / 2.0 |
| read->written | 5.1 / 11.6 | 4.7 / 11.5 | 5.2 / 11.5 | 5.1 / 11.4 | 4.8 / 11.6 |
| written->received | 2.3 / 5.6 | 2.1 / 5.8 | 2.4 / 6.2 | 2.3 / 6.2 | 2.1 / 5.6 |
| total | 16.2 / 420.1 | 14.0 / 324.6 | 16.6 / 322.9 | 16.7 / 297.2 | 14.8 / 246.7 |
| #polls_between_on_polling_thread(proxy) | 0.0 / 44.0 | 0.0 / 57.0 | 0.0 / 46.0 | 0.0 / 37.0 | 0.0 / 36.0 |
| #polls_between_wake_and_poll | 0.0 / 141.0 | 0.0 / 170.0 | 0.0 / 151.0 | 0.0 / 111.0 | 0.0 / 112.0 |
| #ready_at_wake | 0.0 / 88.0 | 0.0 / 141.0 | 0.0 / 127.0 | 0.0 / 116.0 | 0.0 / 141.0 |
| #polled_on_another_worker(proxy_for_stolen) | 0.0 / 1.0 | 0.0 / 1.0 | 0.0 / 1.0 | 0.0 / 1.0 | 0.0 / 1.0 |

a2a-live-100k poll, p50 / p99 (us; # rows are counts)

| stage | native | turn7 | slots50 | tokio | tokio-e7 |
| --- | --- | --- | --- | --- | --- |
| send->epoll_return | 39.5 / 310.5 | 14.0 / 64.2 | 15.3 / 74.7 | 20.7 / 177.2 | 9.6 / 52.9 |
| epoll_return->wake | 4.1 / 24.9 | 2.5 / 15.9 | 3.0 / 18.6 | 1.2 / 11.5 | 0.9 / 6.6 |
| wake->poll | 31.7 / 288.4 | 24.3 / 379.8 | 26.0 / 377.1 | 24.9 / 303.9 | 31.4 / 341.9 |
| poll->read | 0.8 / 1.7 | 0.8 / 1.8 | 0.9 / 1.8 | 0.9 / 1.8 | 0.9 / 1.8 |
| read->written | 4.3 / 8.9 | 4.3 / 9.5 | 4.5 / 9.9 | 4.5 / 9.5 | 4.4 / 9.6 |
| written->received | 2.0 / 24.6 | 1.8 / 41.6 | 1.9 / 33.0 | 1.9 / 31.6 | 1.8 / 35.4 |
| total | 121.4 / 447.5 | 54.8 / 448.0 | 58.8 / 459.3 | 58.7 / 427.0 | 52.5 / 414.2 |
| #polls_between_on_polling_thread(proxy) | 6.0 / 57.0 | 5.0 / 74.0 | 5.0 / 74.0 | 4.0 / 63.0 | 6.0 / 68.0 |
| #polls_between_wake_and_poll | 23.0 / 163.0 | 18.0 / 229.0 | 19.0 / 223.0 | 16.0 / 190.0 | 22.0 / 212.0 |
| #ready_at_wake | 14.0 / 94.0 | 15.0 / 146.0 | 14.0 / 134.0 | 14.0 / 124.0 | 19.0 / 137.0 |
| #polled_on_another_worker(proxy_for_stolen) | 1.0 / 1.0 | 0.0 / 1.0 | 1.0 / 1.0 | 1.0 / 1.0 | 0.0 / 1.0 |

combined-100k control, p50 / p99 (us; # rows are counts)

| stage | native | turn7 | slots50 | tokio | tokio-e7 |
| --- | --- | --- | --- | --- | --- |
| send->epoll_return | 97.5 / 774.5 | 15.1 / 206.1 | 15.8 / 136.0 | 65.2 / 5376.0 | 16.0 / 5441.8 |
| epoll_return->wake | 3.9 / 31.2 | 0.3 / 11.9 | 0.3 / 9.8 | 0.4 / 48.6 | 0.1 / 47.6 |
| wake->poll | 35.9 / 3547.9 | 10.6 / 1402.0 | 1.1 / 1153.5 | 10.8 / 4239.5 | 0.4 / 4092.7 |
| poll->read | 1.0 / 2.0 | 0.9 / 2.0 | 1.0 / 2.0 | 1.0 / 1.9 | 1.0 / 1.9 |
| read->written | 5.6 / 10.9 | 5.2 / 11.0 | 5.5 / 11.1 | 5.3 / 10.6 | 5.4 / 10.4 |
| written->received | 2.9 / 8.3 | 2.5 / 7.2 | 2.6 / 6.7 | 2.9 / 9.0 | 2.7 / 8.2 |
| total | 261.0 / 4842.4 | 71.3 / 1529.7 | 36.1 / 1260.8 | 139.3 / 7653.4 | 32.9 / 7778.4 |
| #polls_between_on_polling_thread(proxy) | 3.0 / 203.0 | 2.0 / 121.0 | 0.0 / 94.0 | 1.0 / 237.0 | 0.0 / 228.0 |
| #polls_between_wake_and_poll | 12.0 / 780.0 | 6.0 / 366.0 | 0.0 / 294.0 | 3.0 / 963.0 | 0.0 / 945.0 |
| #ready_at_wake | 12.0 / 576.0 | 33.0 / 230.0 | 32.0 / 217.0 | 18.0 / 666.0 | 36.0 / 671.0 |
| #polled_on_another_worker(proxy_for_stolen) | 0.0 / 1.0 | 0.0 / 1.0 | 0.0 / 1.0 | 0.0 / 1.0 | 0.0 / 1.0 |

combined-100k poll, p50 / p99 (us; # rows are counts)

| stage | native | turn7 | slots50 | tokio | tokio-e7 |
| --- | --- | --- | --- | --- | --- |
| send->epoll_return | 103.8 / 728.4 | 22.9 / 211.3 | 21.6 / 136.9 | 80.8 / 5022.2 | 20.8 / 5378.2 |
| epoll_return->wake | 6.7 / 33.5 | 2.5 / 16.8 | 2.5 / 15.0 | 1.7 / 45.7 | 0.9 / 45.4 |
| wake->poll | 105.7 / 3048.2 | 96.4 / 1464.9 | 86.0 / 1424.8 | 88.5 / 3887.9 | 117.2 / 3722.9 |
| poll->read | 1.0 / 1.9 | 1.0 / 1.8 | 1.0 / 1.8 | 1.0 / 1.8 | 1.0 / 1.7 |
| read->written | 5.2 / 10.2 | 5.3 / 10.1 | 5.4 / 10.2 | 5.3 / 9.8 | 5.4 / 9.7 |
| written->received | 2.5 / 21.1 | 2.2 / 16.4 | 2.2 / 14.6 | 2.1 / 15.0 | 2.2 / 14.0 |
| total | 326.5 / 5353.3 | 161.2 / 1597.1 | 135.8 / 1566.5 | 242.9 / 7772.9 | 177.6 / 7914.2 |
| #polls_between_on_polling_thread(proxy) | 10.0 / 180.0 | 12.0 / 127.0 | 10.0 / 126.0 | 10.0 / 223.0 | 14.0 / 219.0 |
| #polls_between_wake_and_poll | 35.0 / 671.0 | 33.0 / 361.0 | 30.0 / 347.0 | 30.0 / 887.0 | 38.0 / 896.0 |
| #ready_at_wake | 24.0 / 554.0 | 48.0 / 222.0 | 42.0 / 202.0 | 31.0 / 594.0 | 47.0 / 585.0 |
| #polled_on_another_worker(proxy_for_stolen) | 1.0 / 1.0 | 0.0 / 1.0 | 0.0 / 1.0 | 1.0 / 1.0 | 0.0 / 1.0 |

## Requests near p50 (p45 to p55): mean us per stage, by chain (0% chains omitted)
```
a2a-live-100k	control	native	100%	send->epoll_return=5.2 epoll_return->wake=0.3 wake->poll=0.5 poll->read=1.2 read->written=6.0 written->received=2.7
a2a-live-100k	control	slots50	100%	send->epoll_return=5.3 epoll_return->wake=0.3 wake->poll=1.0 poll->read=1.1 read->written=5.8 written->received=2.8
a2a-live-100k	control	tokio	100%	send->epoll_return=5.2 epoll_return->wake=0.2 wake->poll=1.4 poll->read=1.2 read->written=5.7 written->received=2.8
a2a-live-100k	control	tokio-e7	100%	send->epoll_return=4.9 epoll_return->wake=0.2 wake->poll=1.0 poll->read=1.1 read->written=5.2 written->received=2.4
a2a-live-100k	control	turn7	100%	send->epoll_return=4.7 epoll_return->wake=0.3 wake->poll=0.5 poll->read=1.0 read->written=5.3 written->received=2.3
a2a-live-100k	poll	native	100%	send->epoll_return=55.7 epoll_return->wake=5.2 wake->poll=44.6 poll->read=0.9 read->written=4.7 written->received=3.4
a2a-live-100k	poll	slots50	100%	send->epoll_return=21.9 epoll_return->wake=3.2 wake->poll=25.6 poll->read=0.9 read->written=4.7 written->received=2.8
a2a-live-100k	poll	tokio	100%	send->epoll_return=24.4 epoll_return->wake=1.4 wake->poll=26.6 poll->read=0.9 read->written=4.6 written->received=2.8
a2a-live-100k	poll	tokio-e7	100%	send->epoll_return=11.8 epoll_return->wake=1.0 wake->poll=32.1 poll->read=0.9 read->written=4.5 written->received=2.7
a2a-live-100k	poll	turn7	100%	send->epoll_return=20.2 epoll_return->wake=2.8 wake->poll=24.4 poll->read=0.9 read->written=4.5 written->received=2.6
combined-100k	control	native	100%	send->epoll_return=153.0 epoll_return->wake=5.7 wake->poll=93.4 poll->read=1.1 read->written=5.8 written->received=3.2
combined-100k	control	slots50	100%	send->epoll_return=23.9 epoll_return->wake=0.4 wake->poll=2.4 poll->read=1.0 read->written=5.9 written->received=2.7
combined-100k	control	tokio	100%	send->epoll_return=96.3 epoll_return->wake=1.8 wake->poll=31.7 poll->read=1.0 read->written=5.6 written->received=3.0
combined-100k	control	tokio-e7	100%	send->epoll_return=21.7 epoll_return->wake=0.5 wake->poll=1.3 poll->read=1.0 read->written=5.8 written->received=2.8
combined-100k	control	turn7	100%	send->epoll_return=37.3 epoll_return->wake=0.9 wake->poll=25.6 poll->read=1.0 read->written=5.6 written->received=2.7
combined-100k	poll	native	100%	send->epoll_return=149.6 epoll_return->wake=8.4 wake->poll=150.3 poll->read=1.0 read->written=5.4 written->received=3.8
combined-100k	poll	slots50	100%	send->epoll_return=35.0 epoll_return->wake=3.5 wake->poll=90.7 poll->read=1.0 read->written=5.6 written->received=2.6
combined-100k	poll	tokio	100%	send->epoll_return=119.1 epoll_return->wake=2.6 wake->poll=113.2 poll->read=1.0 read->written=5.3 written->received=2.7
combined-100k	poll	tokio-e7	99%	send->epoll_return=37.8 epoll_return->wake=1.3 wake->poll=131.2 poll->read=1.0 read->written=5.4 written->received=2.4
combined-100k	poll	tokio-e7	1%	send->poll=174.0 poll->read=1.0 read->written=5.4 written->received=2.5
combined-100k	poll	turn7	100%	send->epoll_return=47.1 epoll_return->wake=3.4 wake->poll=102.8 poll->read=1.0 read->written=5.5 written->received=2.6
```
## Requests near p99 (p98.5 to p99.5)
```
a2a-live-100k	control	native	100%	send->epoll_return=221.7 epoll_return->wake=13.9 wake->poll=173.4 poll->read=1.2 read->written=6.1 written->received=3.4
a2a-live-100k	control	slots50	99%	send->epoll_return=31.7 epoll_return->wake=10.0 wake->poll=277.3 poll->read=1.1 read->written=5.7 written->received=3.3
a2a-live-100k	control	slots50	1%	send->poll=317.7 poll->read=3.3 read->written=26.8 written->received=3.0
a2a-live-100k	control	tokio	100%	send->epoll_return=123.4 epoll_return->wake=3.9 wake->poll=164.9 poll->read=1.1 read->written=5.8 written->received=3.3
a2a-live-100k	control	tokio-e7	100%	send->epoll_return=26.7 epoll_return->wake=2.6 wake->poll=212.7 poll->read=1.0 read->written=5.5 written->received=6.2
a2a-live-100k	control	turn7	100%	send->epoll_return=22.8 epoll_return->wake=6.1 wake->poll=290.5 poll->read=1.0 read->written=7.4 written->received=3.2
a2a-live-100k	poll	native	100%	send->epoll_return=208.4 epoll_return->wake=18.0 wake->poll=206.5 poll->read=1.1 read->written=5.6 written->received=9.7
a2a-live-100k	poll	slots50	100%	send->epoll_return=38.1 epoll_return->wake=14.4 wake->poll=364.5 poll->read=1.1 read->written=5.4 written->received=42.3
a2a-live-100k	poll	tokio	100%	send->epoll_return=103.5 epoll_return->wake=6.7 wake->poll=277.8 poll->read=1.0 read->written=5.2 written->received=31.3
a2a-live-100k	poll	tokio-e7	99%	send->epoll_return=25.8 epoll_return->wake=3.8 wake->poll=339.1 poll->read=1.0 read->written=5.3 written->received=42.6
a2a-live-100k	poll	tokio-e7	1%	send->poll=416.3 poll->read=1.3 read->written=6.7 written->received=2.2
a2a-live-100k	poll	turn7	100%	send->epoll_return=27.7 epoll_return->wake=11.9 wake->poll=360.9 poll->read=1.0 read->written=5.1 written->received=41.8
combined-100k	control	native	85%	send->epoll_return=337.9 epoll_return->wake=18.1 wake->poll=2522.1 poll->read=1.2 read->written=6.2 written->received=5.7
combined-100k	control	native	15%	send->poll=6560.3 poll->read=1.0 read->written=5.4 written->received=4.1
combined-100k	control	slots50	95%	send->epoll_return=31.9 epoll_return->wake=4.6 wake->poll=1208.9 poll->read=1.1 read->written=13.5 written->received=4.8
combined-100k	control	slots50	5%	send->poll=1726.2 poll->read=0.9 read->written=4.1 written->received=4.1
combined-100k	control	tokio	97%	send->epoll_return=4260.5 epoll_return->wake=32.2 wake->poll=3296.9 poll->read=1.1 read->written=5.9 written->received=3.8
combined-100k	control	tokio	3%	send->poll=6722.9 poll->read=1.2 read->written=6.0 written->received=4.3
combined-100k	control	tokio-e7	97%	send->epoll_return=4301.6 epoll_return->wake=34.2 wake->poll=3268.0 poll->read=1.1 read->written=5.7 written->received=4.0
combined-100k	control	tokio-e7	3%	send->poll=4817.6 poll->read=1.2 read->written=5.3 written->received=3.4
combined-100k	control	turn7	96%	send->epoll_return=75.2 epoll_return->wake=4.3 wake->poll=1449.5 poll->read=1.1 read->written=6.1 written->received=5.5
combined-100k	control	turn7	4%	send->poll=1993.9 poll->read=1.0 read->written=5.1 written->received=3.3
combined-100k	poll	native	74%	send->epoll_return=310.0 epoll_return->wake=20.5 wake->poll=2232.7 poll->read=1.1 read->written=6.0 written->received=11.4
combined-100k	poll	native	26%	send->poll=6990.1 poll->read=1.2 read->written=5.8 written->received=3.2
combined-100k	poll	slots50	87%	send->epoll_return=35.4 epoll_return->wake=5.6 wake->poll=1595.0 poll->read=1.1 read->written=6.0 written->received=2.9
combined-100k	poll	slots50	13%	send->poll=3375.9 poll->read=0.9 read->written=4.8 written->received=3.0
combined-100k	poll	tokio	91%	send->epoll_return=3844.9 epoll_return->wake=38.4 wake->poll=3887.9 poll->read=1.1 read->written=5.7 written->received=4.3
combined-100k	poll	tokio	9%	send->poll=7234.7 poll->read=1.2 read->written=5.9 written->received=2.9
combined-100k	poll	tokio-e7	93%	send->epoll_return=4036.7 epoll_return->wake=34.7 wake->poll=3724.0 poll->read=1.1 read->written=5.6 written->received=2.6
combined-100k	poll	tokio-e7	7%	send->poll=7190.4 poll->read=1.2 read->written=6.4 written->received=3.2
combined-100k	poll	turn7	95%	send->epoll_return=67.7 epoll_return->wake=7.5 wake->poll=1515.8 poll->read=1.1 read->written=5.8 written->received=3.0
combined-100k	poll	turn7	5%	send->poll=1941.4 poll->read=1.1 read->written=6.0 written->received=2.9
```

## Reactor: case server measure n mean p50 p99
```
a2a-live-100k	native	zero-timeout calls a second	5	167.087	157.57	201.21
a2a-live-100k	native	zero-timeout call us	7654	2.028	0.36	15.82
a2a-live-100k	native	zero-timeout events	7654	13.136	1.00	97.00
a2a-live-100k	native	no thread in epoll_wait, gap us	368449	39.565	10.41	296.14
a2a-live-100k	native	share of window with no thread in epoll_wait	5	0.319	0.29	0.36
a2a-live-100k	native	epoll_wait us	360795	87.816	4.75	1059.16
a2a-live-100k	native	events a return	360795	11.287	1.00	97.00
a2a-live-100k	slots50	zero-timeout calls a second	5	11250.402	10864.55	12234.25
a2a-live-100k	slots50	zero-timeout call us	483756	0.631	0.14	7.23
a2a-live-100k	slots50	zero-timeout events	483756	4.372	0.00	62.00
a2a-live-100k	slots50	no thread in epoll_wait, gap us	906851	14.317	7.32	66.07
a2a-live-100k	slots50	share of window with no thread in epoll_wait	5	0.302	0.29	0.32
a2a-live-100k	slots50	epoll_wait us	423095	70.593	4.69	864.37
a2a-live-100k	slots50	events a return	423095	5.058	1.00	52.00
a2a-live-100k	tokio	zero-timeout calls a second	5	3209.596	3540.94	3623.70
a2a-live-100k	tokio	zero-timeout call us	142178	1.410	0.26	10.72
a2a-live-100k	tokio	zero-timeout events	142178	11.947	1.00	93.00
a2a-live-100k	tokio	no thread in epoll_wait, gap us	467798	29.759	12.78	184.84
a2a-live-100k	tokio	share of window with no thread in epoll_wait	5	0.314	0.34	0.36
a2a-live-100k	tokio	epoll_wait us	325620	95.580	4.91	1058.38
a2a-live-100k	tokio	events a return	325620	7.639	1.00	66.00
a2a-live-100k	tokio-e7	zero-timeout calls a second	5	25674.948	25504.16	28752.63
a2a-live-100k	tokio-e7	zero-timeout call us	1148211	0.419	0.11	4.48
a2a-live-100k	tokio-e7	zero-timeout events	1148211	2.851	0.00	43.00
a2a-live-100k	tokio-e7	no thread in epoll_wait, gap us	1403066	9.632	6.09	52.64
a2a-live-100k	tokio-e7	share of window with no thread in epoll_wait	5	0.302	0.30	0.34
a2a-live-100k	tokio-e7	epoll_wait us	254855	122.496	24.86	1060.15
a2a-live-100k	tokio-e7	events a return	254855	3.445	1.00	30.00
a2a-live-100k	turn7	zero-timeout calls a second	5	22818.709	22420.75	25744.05
a2a-live-100k	turn7	zero-timeout call us	1021009	0.382	0.11	4.80
a2a-live-100k	turn7	zero-timeout events	1021009	2.622	0.00	49.00
a2a-live-100k	turn7	no thread in epoll_wait, gap us	1305470	10.646	6.63	67.82
a2a-live-100k	turn7	share of window with no thread in epoll_wait	5	0.311	0.30	0.36
a2a-live-100k	turn7	epoll_wait us	284461	108.846	9.55	1059.23
a2a-live-100k	turn7	events a return	284461	5.165	1.00	50.00
combined-100k	native	zero-timeout calls a second	5	788.144	735.11	1128.96
combined-100k	native	zero-timeout call us	32658	5.543	4.06	21.76
combined-100k	native	zero-timeout events	32658	33.894	26.00	128.00
combined-100k	native	no thread in epoll_wait, gap us	265707	118.271	32.14	756.37
combined-100k	native	share of window with no thread in epoll_wait	5	0.753	0.78	0.80
combined-100k	native	epoll_wait us	233049	44.901	3.36	710.60
combined-100k	native	events a return	233049	12.819	2.00	90.00
combined-100k	slots50	zero-timeout calls a second	5	21340.397	22090.88	22867.36
combined-100k	slots50	zero-timeout call us	888165	0.746	0.17	6.54
combined-100k	slots50	zero-timeout events	888165	3.634	0.00	37.00
combined-100k	slots50	no thread in epoll_wait, gap us	1117304	26.956	19.01	123.53
combined-100k	slots50	share of window with no thread in epoll_wait	5	0.723	0.75	0.77
combined-100k	slots50	epoll_wait us	229139	49.184	2.62	743.66
combined-100k	slots50	events a return	229139	3.904	2.00	31.00
combined-100k	tokio	zero-timeout calls a second	5	3568.277	3584.63	3690.03
combined-100k	tokio	zero-timeout call us	142782	2.901	1.33	16.14
combined-100k	tokio	zero-timeout events	142782	17.725	8.00	96.00
combined-100k	tokio	no thread in epoll_wait, gap us	347516	89.905	30.50	579.18
combined-100k	tokio	share of window with no thread in epoll_wait	5	0.781	0.78	0.79
combined-100k	tokio	epoll_wait us	204734	40.817	3.39	489.92
combined-100k	tokio	events a return	204734	7.647	2.00	67.00
combined-100k	tokio-e7	zero-timeout calls a second	5	28684.524	28631.79	28991.90
combined-100k	tokio-e7	zero-timeout call us	1147721	0.620	0.13	5.73
combined-100k	tokio-e7	zero-timeout events	1147721	3.154	0.00	35.00
combined-100k	tokio-e7	no thread in epoll_wait, gap us	1291906	23.896	11.92	147.09
combined-100k	tokio-e7	share of window with no thread in epoll_wait	5	0.772	0.77	0.79
combined-100k	tokio-e7	epoll_wait us	144185	58.453	6.39	534.97
combined-100k	tokio-e7	events a return	144185	3.224	1.00	27.00
combined-100k	turn7	zero-timeout calls a second	5	27718.469	27978.36	28281.92
combined-100k	turn7	zero-timeout call us	1109038	0.635	0.12	6.43
combined-100k	turn7	zero-timeout events	1109038	2.943	0.00	36.00
combined-100k	turn7	no thread in epoll_wait, gap us	1297074	23.655	11.40	174.38
combined-100k	turn7	share of window with no thread in epoll_wait	5	0.767	0.77	0.78
combined-100k	turn7	epoll_wait us	188036	45.870	3.48	510.36
combined-100k	turn7	events a return	188036	4.356	1.00	38.00
```

Raw rows (2.4 GB): /u01/tmp/claude-1000/s/109187960598/scratchpad/stages/out ; per-task tables: /u01/tmp/claude-1000/s/109187960598/scratchpad/stages/an.txt ; code: /u01/tmp/claude-1000/s/109187960598/scratchpad/stages (run.py, an.py, epoll.c, clones with the patch).
