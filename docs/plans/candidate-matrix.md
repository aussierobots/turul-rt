# Runtime candidate matrix

A record of one earlier revision, kept for its HTTP, reactor and first-candidate findings; it is not regenerated. Current scheduler figures for every candidate are in [`scheduler-results.md`](scheduler-results.md). Revision measured: `2f7c2f637ff1`; files changed and not committed at the time: 1 for the scheduler results and 16 for the HTTP results (result files, documents and scripts, no crate source).

## What the measurements say

No candidate is best at everything. Which one wins depends on the workload class. The reference is behind the first-party candidates on spawn, yield and message-pair cost and on HTTP request tail latency. Medians of process medians with 95% intervals; the tables below have them.

- **Spawning and joining tasks: the first-party executor beats plain Tokio, the reference does not.** At the three spawn sites (from outside, from a worker, from four workers) `worker-local` costs 0.57× to 0.69× of plain Tokio's time, `borrowed` 0.77× to 0.94× and the reference 3.80× to 6.23×; with one to eight producers `worker-local` costs 0.40× to 0.65×, `borrowed` 0.53× to 0.85× and the reference 3.61× to 6.74×. Every interval is apart from plain Tokio's. *(high: seven processes a cell, one machine)*
- **Making the runtime current once per worker saves 30 to 54 ns a spawn.** `worker-local` is below `borrowed` at all three spawn sites with the intervals apart, with and without a slot at four producers (133 against 107 ns). It does not change yields or message pairs (the intervals overlap). *(high)*
- **Message passing is where plain Tokio is ahead, and a slot narrows the gap without closing it.** With twelve workers a yield costs 263 ns on plain Tokio, 382 on `worker-local`, 311 with a slot and 1096 on the reference; a message pair costs 381, 872, 802 and 1726 ns. The first-party candidates are 2.10× to 2.30× plain Tokio on pairs and the reference takes 1.97× to 2.15× their time; a slot takes 19% off yields and 8% off pairs. A slot only one worker can see cut pairs by a third and failed the fairness test (`performance-investigation.md`), so it is not a candidate. *(high)*
- **The slot costs spawning.** At four and eight producers `worker-local-slots` is 1.12× and 1.23× `worker-local`, the intervals apart; at one and two producers the cost is within noise. So a slot trades spawn cost for message passing, as the earlier study of the variant found. *(high)*
- **The reference gets slower as workers are added; `worker-local` does not.** Four producers spawning, from 2 to 18 workers: the reference goes from 406 to 1362 ns, plain Tokio from 271 to 162, `worker-local` from 150 to 96. `worker-local` is below plain Tokio at every worker count measured. *(high)*
- **Timers are 6× more precise on native; an idle task is not cheaper.** A 1 ms timer fires 0.26 ms late on `worker-local` and 1.52 ms on plain Tokio (Tokio's timer wheel ticks at 1 ms). A cancelled task is seen to stop in 18.8 µs against 21.3. An idle task costs 374 bytes on `worker-local`, 344 on the reference, 283 on plain Tokio and 473 on the Turul Tokio backend. A wake-up across threads, the ping-pong workload, costs 6673 to 6965 ns over all series. *(high for timers, medium for the rest)*
- **Burst size does not change the order.** Four producers spawning 64 to 1,024 tasks each: `worker-local` is below plain Tokio at every size (0.62× to 0.82× of its time), and the reference above it. *(medium: seven processes)*
- **Under a skewed load at 0.7 of capacity the first-party candidates have lower tail medians, not all of them separably.** Short requests' 99th percentile is 0.90× to 0.93× of the reference's and 0.86× to 0.89× of plain Tokio's; the 99.9th is 0.69× to 0.72× and 0.63× to 0.66×; the control requests' (status and cancel, almost no work) 99th is 0.88× to 0.91× and 0.78× to 0.81×. Intervals are apart from both the reference and plain Tokio on all three for `worker-local`. The median of the heavy requests (1 ms of work) is within 4% of the reference's. At 0.4 the medians of the short requests' 99th percentile lie within 17% of one another over all series. Nothing was lost in any run. *(low to medium: five processes a cell, and the size of the effect differs between sessions)*
- **The extra cost of an event on native is on the workers, in both user and system time.** A server running any native candidate executes 1.68× to 1.75× Tokio's instructions for each event (the candidates within 4% of one another). By the kernel's per-thread counters the workers' user time for an event is 11.9 to 15.9 µs on the candidates and 8.7 on Tokio, while their system time is 15.5 to 19.3 µs against 9.9; the reactor thread adds 1.2 to 1.3 µs. Which code and which calls take it is not measured here (the next paragraph tests one source). An earlier session, in which each server was loaded by a client of its own backend, showed no difference in user time, so the split is sensitive to how the load arrives. *(low to medium)*
- **Waking the reactor only for an earlier timer removes about a tenth of an event's instructions and none of a request's, and leaves most of the gap to Tokio.** On a patched copy of `async-io` (an experiment, not kept; the last section), the processor's instructions for an event fall by 9% to 11% on the reference and `worker-local`, which is 20% to 24% of the difference between each and Tokio. A request's instructions do not change (within 1%); timer lateness is compared in the last section. Most of what native spends on an event beyond Tokio is therefore not explained: it does not change with the choice among these candidates, and this wake-up is a fifth of it. *(medium)*
- **No candidate changes HTTP throughput.** With 1,000 clients on four workers every native candidate serves 164147 to 165023 requests a second, 0.87× of Tokio's 189092, with no run's range reaching Tokio's, and costs 1.27× to 1.29× of Tokio's CPU for each request. The candidates are within 0.5% of one another while their spawn costs differ by a factor of 6: that difference in spawn cost does not show in HTTP throughput here. No failed request in any run. *(medium: five runs a cell)*
- **The first-party candidates halve the 99th-percentile request latency at that load.** 6.7 to 6.8 ms against 13.3 on the reference and 13.6 on Tokio; every first-party run is below every run of the other two. A closed loop at full load measures queueing, so this is a tail and fairness result, not a speed result. *(medium)*
- **Open event streams cost native more CPU than Tokio, and no candidate is shown to change that.** With 1,000 open streams every native candidate costs 1.38× to 1.78× of Tokio's CPU for each event (`worker-local` the lowest at 1.38×, `borrowed` the highest at 1.78×); the runs of each first-party candidate overlap the reference's, so the order among them is not established. The median 99th percentile of event lateness is lower on every native candidate (0.41 to 0.44 ms against Tokio's 1.05); the runs overlap Tokio's for `reference`, and no run failed. *(medium)*

## Which candidate leads each workload

The candidate with the best median in each column, the candidates whose intervals overlap its (the data do not separate them), and whether the leader is apart from plain Tokio (the Turul Tokio backend is in the tables below). Intervals are 95% bootstrap intervals for the process medians, and the smallest to largest run for the HTTP rows. `reference` is the default.

| workload | column | leader | not separated from it | against plain Tokio |
| --- | --- | --- | --- | --- |
| spawn and join | outside/trivial (6) | worker-local | worker-local-slots | leader ahead |
|  | inside/trivial (6) | worker-local | worker-local-slots | leader ahead |
|  | producers4/trivial (6) | worker-local | none | leader ahead |
| producers (ns a task) | 1 | worker-local | worker-local-slots | leader ahead |
|  | 2 | worker-local | worker-local-slots | leader ahead |
|  | 4 | worker-local | none | leader ahead |
|  | 8 | worker-local | none | leader ahead |
| worker scaling (ns) | producers4/trivial (2) | worker-local | none | leader ahead |
|  | producers4/trivial (4) | worker-local | none | leader ahead |
|  | producers4/trivial (8) | worker-local | none | leader ahead |
|  | producers4/trivial (12) | worker-local | none | leader ahead |
|  | producers4/trivial (18) | worker-local | none | leader ahead |
|  | inside/yields (4) | worker-local-slots | borrowed-slots | Tokio ahead |
|  | inside/yields (18) | worker-local-slots | borrowed-slots | Tokio ahead |
|  | inside/pingpong (4) | worker-local-slots | borrowed-slots | Tokio ahead |
|  | inside/pingpong (18) | worker-local-slots | borrowed-slots | Tokio ahead |
| burst size (ns a task) | 64 | worker-local | none | leader ahead |
|  | 128 | worker-local | none | leader ahead |
|  | 256 | worker-local | none | leader ahead |
|  | 257 | worker-local | none | leader ahead |
|  | 512 | worker-local | none | leader ahead |
|  | 1024 | worker-local | worker-local-slots | leader ahead |
| yields and message pairs (ns) | inside/yields (12) | worker-local-slots | borrowed-slots | Tokio ahead |
|  | inside/pingpong (12) | worker-local-slots | borrowed-slots | Tokio ahead |
| latency, throughput, memory | wake_pingpong [ns_per_roundtrip] | worker-local | reference, borrowed, borrowed-slots | level |
|  | timer_accuracy [ms_late] | worker-local-slots | reference, borrowed, worker-local, borrowed-slots | leader ahead |
|  | cancel_latency [us_to_observe] | borrowed | reference, worker-local, borrowed-slots, worker-local-slots | leader ahead |
|  | idle_memory [bytes_per_idle_task] | reference | none | Tokio ahead |
|  | runtime_init [us] | worker-local-slots | borrowed, worker-local, borrowed-slots | leader ahead |
| channel throughput (higher is better) | mpsc_throughput [msgs_per_s] | reference | borrowed, borrowed-slots | not like with like |
| tail under skew | short_p99_us at 0.4 | borrowed | reference, worker-local, borrowed-slots, worker-local-slots | level |
|  | short_p999_us at 0.4 | borrowed | reference, worker-local, borrowed-slots, worker-local-slots | level |
|  | control_p99_us at 0.4 | borrowed | reference, worker-local, borrowed-slots, worker-local-slots | level |
|  | control_p999_us at 0.4 | borrowed | reference, worker-local, borrowed-slots, worker-local-slots | level |
|  | short_p99_us at 0.7 | worker-local | borrowed, borrowed-slots, worker-local-slots | leader ahead |
|  | short_p999_us at 0.7 | borrowed-slots | reference, borrowed, worker-local, worker-local-slots | level |
|  | control_p99_us at 0.7 | borrowed | reference, worker-local, borrowed-slots, worker-local-slots | level |
|  | control_p999_us at 0.7 | worker-local-slots | borrowed, worker-local, borrowed-slots | leader ahead |
| HTTP and event streams | CPU µs per request | borrowed | reference, worker-local, borrowed-slots, worker-local-slots | Tokio ahead |
|  | request p99 ms | borrowed-slots | borrowed, worker-local, worker-local-slots | leader ahead |
|  | CPU µs per event | worker-local | reference, borrowed, borrowed-slots, worker-local-slots | Tokio ahead |
|  | instructions per event | worker-local | reference, borrowed, borrowed-slots, worker-local-slots | Tokio ahead |
|  | event lateness p99 ms | borrowed-slots | reference, borrowed, worker-local, worker-local-slots | leader ahead |
| HTTP throughput (higher is better) | requests a second | worker-local | reference, borrowed, borrowed-slots, worker-local-slots | Tokio ahead |

## Spawn, yield and message-pair cost

Nanoseconds per task (per yield or per pair for the last two), lower is better; the median of the process medians and its 95% interval; the workers are in brackets. **Bold** is the lowest in the column and † marks one whose interval overlaps it. The direct rows run the executor alone, with no turul-rt layer.

| series | outside/trivial (6) | inside/trivial (6) | producers4/trivial (6) | inside/yields (12) | inside/pingpong (12) |
| --- | --- | --- | --- | --- | --- |
| plain-tokio | 210 (209–211) | 205 (202–207) | 146 (145–147) | **263 (261–264)** | **381 (379–384)** |
| turul-tokio | 448 (442–454) | 322 (313–324) | 195 (190–199) | 396 (388–398) | 490 (481–494) |
| reference | 799 (793–805) | 807 (782–834) | 909 (902–958) | 1096 (1076–1108) | 1726 (1701–1731) |
| borrowed | 198 (198–199) | 157 (152–159) | 127 (126–128) | 376 (372–380) | 878 (872–885) |
| worker-local | 144 (144–146) | 117 (116–118) | 97 (95–97) | 382 (379–389) | 872 (867–877) |
| borrowed-slots | 198 (196–202) | 154 (153–155) | 133 (132–134) | 313 (309–320) | 808 (801–813) |
| worker-local-slots | 144 (144–145) | 119 (117–120) | 107 (106–110) | 311 (309–319) | 802 (797–803) |
| direct-async-executor | 603 (588–607) | 584 (582–585) | 586 (582–591) | 1022 (1020–1031) | 1714 (1701–1741) |
| direct-first-party | **119 (118–120)** | **94 (94–95)** | **84 (80–85)** | 391 (378–395) | 856 (852–860) |

The same against plain Tokio (✓ the interval is apart and lower, ✗ apart and higher, = overlapping):

| series | outside/trivial (6) | inside/trivial (6) | producers4/trivial (6) | inside/yields (12) | inside/pingpong (12) |
| --- | --- | --- | --- | --- | --- |
| plain-tokio | 1.00× = | 1.00× = | 1.00× = | 1.00× = | 1.00× = |
| turul-tokio | 2.13× ✗ | 1.57× ✗ | 1.34× ✗ | 1.51× ✗ | 1.29× ✗ |
| reference | 3.80× ✗ | 3.94× ✗ | 6.23× ✗ | 4.17× ✗ | 4.53× ✗ |
| borrowed | 0.94× ✓ | 0.77× ✓ | 0.87× ✓ | 1.43× ✗ | 2.30× ✗ |
| worker-local | 0.69× ✓ | 0.57× ✓ | 0.66× ✓ | 1.45× ✗ | 2.29× ✗ |
| borrowed-slots | 0.94× ✓ | 0.75× ✓ | 0.91× ✓ | 1.19× ✗ | 2.12× ✗ |
| worker-local-slots | 0.69× ✓ | 0.58× ✓ | 0.73× ✓ | 1.18× ✗ | 2.10× ✗ |
| direct-async-executor | 2.87× ✗ | 2.85× ✗ | 4.01× ✗ | 3.89× ✗ | 4.50× ✗ |
| direct-first-party | 0.57× ✓ | 0.46× ✓ | 0.58× ✓ | 1.49× ✗ | 2.25× ✗ |

### Producers

A trivial task spawned by one to eight tasks on workers at once, six workers, 1,000 tasks a round.

| series | 1 | 2 | 4 | 8 |
| --- | --- | --- | --- | --- |
| plain-tokio | 203 (202–206) | 267 (266–267) | 148 (146–151) | 148 (146–154) |
| turul-tokio | 326 (324–326) | 241 (240–242) | 197 (193–201) | 189 (187–206) |
| reference | 789 (787–801) | 965 (961–992) | 914 (912–944) | 998 (953–1014) |
| borrowed | 156 (154–158) | 141 (139–146) | 126 (122–127) | 119 (117–124) |
| worker-local | 117 (116–140) | 107 (106–108) | 96 (94–98) | 91 (91–96) |
| borrowed-slots | 160 (157–164) | 143 (142–143) | 137 (134–144) | 137 (133–140) |
| worker-local-slots | 119 (118–123) | 107 (106–108) | 108 (106–113) | 112 (109–117) |
| direct-async-executor | 584 (579–592) | 661 (657–663) | 604 (584–625) | 636 (623–665) |
| direct-first-party | **96 (95–97)** | **87 (84–88)** | **82 (81–86)** | **82 (80–87)** |

| series | 1 | 2 | 4 | 8 |
| --- | --- | --- | --- | --- |
| plain-tokio | 1.00× = | 1.00× = | 1.00× = | 1.00× = |
| turul-tokio | 1.61× ✗ | 0.90× ✓ | 1.33× ✗ | 1.28× ✗ |
| reference | 3.89× ✗ | 3.61× ✗ | 6.18× ✗ | 6.74× ✗ |
| borrowed | 0.77× ✓ | 0.53× ✓ | 0.85× ✓ | 0.80× ✓ |
| worker-local | 0.58× ✓ | 0.40× ✓ | 0.65× ✓ | 0.61× ✓ |
| borrowed-slots | 0.79× ✓ | 0.54× ✓ | 0.93× ✓ | 0.93× ✓ |
| worker-local-slots | 0.59× ✓ | 0.40× ✓ | 0.73× ✓ | 0.76× ✓ |
| direct-async-executor | 2.88× ✗ | 2.48× ✗ | 4.08× ✗ | 4.30× ✗ |
| direct-first-party | 0.47× ✓ | 0.33× ✓ | 0.55× ✓ | 0.55× ✓ |

### Workers

| series | producers4/trivial (2) | producers4/trivial (4) | producers4/trivial (8) | producers4/trivial (12) | producers4/trivial (18) | inside/yields (4) | inside/yields (18) | inside/pingpong (4) | inside/pingpong (18) |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| plain-tokio | 271 (267–274) | 180 (180–181) | 161 (158–165) | 161 (159–163) | 162 (158–163) | **267 (263–269)** | **259 (256–272)** | **474 (472–483)** | **377 (375–378)** |
| turul-tokio | 334 (325–339) | 240 (235–247) | 223 (221–228) | 222 (220–230) | 214 (213–219) | 348 (343–355) | 391 (379–398) | 522 (515–526) | 477 (452–482) |
| reference | 406 (402–429) | 789 (785–798) | 1057 (1021–1141) | 1298 (1270–1304) | 1362 (1347–1477) | 754 (749–764) | 1093 (1066–1169) | 1712 (1696–1811) | 1686 (1662–1689) |
| borrowed | 193 (178–242) | 131 (125–134) | 139 (136–142) | 123 (120–128) | 120 (119–126) | 395 (393–420) | 372 (368–397) | 907 (888–967) | 787 (776–791) |
| worker-local | 150 (130–157) | 96 (94–100) | 103 (103–105) | 99 (98–101) | 96 (96–98) | 382 (362–415) | 382 (379–394) | 918 (891–923) | 778 (772–784) |
| borrowed-slots | 227 (225–288) | 160 (159–165) | 150 (148–152) | 147 (144–160) | 146 (145–148) | 328 (316–338) | 315 (314–319) | 841 (831–864) | 759 (737–767) |
| worker-local-slots | 201 (183–221) | 132 (127–136) | 118 (116–120) | 120 (119–127) | 118 (118–120) | 318 (297–323) | 314 (310–319) | 825 (810–862) | 752 (741–760) |
| direct-async-executor | 290 (282–306) | 521 (513–526) | 682 (679–708) | 847 (829–877) | 931 (924–981) | 737 (710–759) | 1035 (1029–1050) | 1694 (1686–1735) | 1663 (1647–1714) |
| direct-first-party | **114 (109–116)** | **83 (81–85)** | **89 (88–89)** | **86 (86–87)** | **85 (84–86)** | 358 (333–386) | 389 (385–394) | 867 (847–893) | 762 (750–774) |

| series | producers4/trivial (2) | producers4/trivial (4) | producers4/trivial (8) | producers4/trivial (12) | producers4/trivial (18) | inside/yields (4) | inside/yields (18) | inside/pingpong (4) | inside/pingpong (18) |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| plain-tokio | 1.00× = | 1.00× = | 1.00× = | 1.00× = | 1.00× = | 1.00× = | 1.00× = | 1.00× = | 1.00× = |
| turul-tokio | 1.23× ✗ | 1.33× ✗ | 1.39× ✗ | 1.38× ✗ | 1.32× ✗ | 1.30× ✗ | 1.51× ✗ | 1.10× ✗ | 1.27× ✗ |
| reference | 1.50× ✗ | 4.38× ✗ | 6.57× ✗ | 8.06× ✗ | 8.41× ✗ | 2.82× ✗ | 4.22× ✗ | 3.61× ✗ | 4.47× ✗ |
| borrowed | 0.71× ✓ | 0.73× ✓ | 0.86× ✓ | 0.76× ✓ | 0.74× ✓ | 1.48× ✗ | 1.44× ✗ | 1.91× ✗ | 2.09× ✗ |
| worker-local | 0.55× ✓ | 0.53× ✓ | 0.64× ✓ | 0.61× ✓ | 0.59× ✓ | 1.43× ✗ | 1.47× ✗ | 1.94× ✗ | 2.06× ✗ |
| borrowed-slots | 0.84× = | 0.89× ✓ | 0.93× ✓ | 0.91× = | 0.90× ✓ | 1.23× ✗ | 1.22× ✗ | 1.77× ✗ | 2.01× ✗ |
| worker-local-slots | 0.74× ✓ | 0.73× ✓ | 0.73× ✓ | 0.75× ✓ | 0.73× ✓ | 1.19× ✗ | 1.21× ✗ | 1.74× ✗ | 1.99× ✗ |
| direct-async-executor | 1.07× ✗ | 2.89× ✗ | 4.24× ✗ | 5.26× ✗ | 5.75× ✗ | 2.76× ✗ | 4.00× ✗ | 3.57× ✗ | 4.41× ✗ |
| direct-first-party | 0.42× ✓ | 0.46× ✓ | 0.55× ✓ | 0.53× ✓ | 0.52× ✓ | 1.34× ✗ | 1.50× ✗ | 1.83× ✗ | 2.02× ✗ |

### Burst size

Four producers, each spawning this many tasks in a round, six workers. Tokio's local queue holds 256 tasks.

| series | 64 | 128 | 256 | 257 | 512 | 1024 |
| --- | --- | --- | --- | --- | --- | --- |
| plain-tokio | 199 (197–201) | 167 (163–170) | 150 (148–158) | 153 (148–154) | 141 (138–144) | 136 (134–144) |
| turul-tokio | 272 (268–274) | 231 (228–254) | 206 (199–212) | 196 (194–211) | 185 (182–206) | 182 (177–202) |
| reference | 951 (949–955) | 953 (942–998) | 935 (909–956) | 964 (906–993) | 887 (875–953) | 884 (845–892) |
| borrowed | 186 (184–188) | 145 (143–146) | 126 (125–133) | 124 (123–129) | 119 (118–120) | 117 (116–120) |
| worker-local | 164 (163–167) | 125 (121–126) | 96 (95–105) | 96 (94–100) | 89 (87–89) | 85 (83–88) |
| borrowed-slots | 204 (200–212) | 158 (156–164) | 138 (135–142) | 137 (134–140) | 126 (125–129) | 127 (122–133) |
| worker-local-slots | 179 (178–188) | 138 (135–140) | 112 (110–118) | 108 (107–109) | 97 (96–104) | 90 (88–94) |
| direct-async-executor | 643 (632–662) | 625 (621–627) | 613 (599–656) | 595 (591–599) | 573 (563–594) | 549 (542–563) |
| direct-first-party | **141 (140–143)** | **107 (104–109)** | **83 (81–89)** | **81 (79–82)** | **73 (73–84)** | **69 (69–74)** |

## Latency, throughput and memory

One process of each series in turn, seven rounds, six workers on the multi-thread flavour. Lower is better except for `mpsc_throughput`. The channel of plain Tokio is Tokio's own, and every other series uses the Turul channel, so that row does not compare schedulers.

### wake_pingpong

| series | wake_pingpong [ns_per_roundtrip] |
| --- | --- |
| plain-tokio | 6739 (6680–6785) † |
| turul-tokio | 6965 (6863–7024) |
| reference | 6837 (6693–6962) † |
| borrowed | 6763 (6642–6779) † |
| worker-local | **6673 (6623–6783)** |
| borrowed-slots | 6905 (6750–6946) † |
| worker-local-slots | 6827 (6790–6960) |

### timer_accuracy

| series | timer_accuracy [ms_late] |
| --- | --- |
| plain-tokio | 1.525 (1.523–1.526) |
| turul-tokio | 1.525 (1.523–1.530) |
| reference | 0.258 (0.257–0.258) † |
| borrowed | 0.257 (0.257–0.258) † |
| worker-local | 0.257 (0.257–0.258) † |
| borrowed-slots | 0.257 (0.257–0.257) † |
| worker-local-slots | **0.257 (0.257–0.258)** |

### cancel_latency

| series | cancel_latency [us_to_observe] |
| --- | --- |
| plain-tokio | 21.3 (21.2–21.6) |
| turul-tokio | 20.9 (20.4–21.4) |
| reference | 18.8 (18.3–19.0) † |
| borrowed | **18.3 (15.4–20.3)** |
| worker-local | 18.8 (16.8–21.8) † |
| borrowed-slots | 20.2 (19.0–20.9) † |
| worker-local-slots | 19.8 (18.6–21.2) † |

### idle_memory

| series | idle_memory [bytes_per_idle_task] |
| --- | --- |
| plain-tokio | **283 (283–283)** |
| turul-tokio | 473 (472–473) |
| reference | 344 (342–346) |
| borrowed | 370 (370–372) |
| worker-local | 374 (370–375) |
| borrowed-slots | 370 (370–372) |
| worker-local-slots | 372 (370–375) |

### runtime_init

| series | runtime_init [us] |
| --- | --- |
| plain-tokio | 35.4 (34.5–37.9) |
| turul-tokio | 35.4 (34.9–37.2) |
| reference | 28.8 (28.7–29.2) |
| borrowed | 25.9 (25.8–26.0) † |
| worker-local | 25.7 (25.4–26.1) † |
| borrowed-slots | 25.8 (25.7–26.1) † |
| worker-local-slots | **25.5 (25.5–26.2)** |

### mpsc_throughput

| series | mpsc_throughput [msgs_per_s] |
| --- | --- |
| plain-tokio | 8982330 (8911770–9020840) |
| turul-tokio | 20944100 (19964000–21302700) |
| reference | **21992900 (21630800–22694700)** |
| borrowed | 21207100 (21063700–22139500) † |
| worker-local | 21312200 (21283700–21432100) |
| borrowed-slots | 20794600 (20558700–21635600) † |
| worker-local-slots | 21077600 (20625900–21222200) |

### spawn_join

| series | spawn_join [ns_per_task] |
| --- | --- |
| plain-tokio | 185 (183–187) |
| turul-tokio | 367 (351–381) |
| reference | 589 (584–637) |
| borrowed | 153 (153–157) |
| worker-local | 120 (119–122) † |
| borrowed-slots | 154 (153–155) |
| worker-local-slots | **120 (116–120)** |

## Tail latency under a skewed load

Open-loop arrivals at a fraction of four workers' capacity (the load in the column): 94% short requests (20 µs of work), 5% heavy (1 ms) and 1% control (almost none), each stamped with its intended arrival so a slow server cannot hide its tail. Latency in microseconds from the intended arrival to completion; the median of five processes with its interval; lower is better. Every run completed every request (`lost` is 0).

### short_p50_us

| series | short_p50_us at 0.4 | short_p50_us at 0.7 |
| --- | --- | --- |
| plain-tokio | 28 (27–30) † | 32 (31–41) † |
| turul-tokio | 29 (29–30) | 36 (31–44) † |
| reference | 28 (28–29) † | **31 (31–37)** |
| borrowed | **27 (27–28)** | 35 (33–37) † |
| worker-local | 28 (28–29) † | 35 (25–36) † |
| borrowed-slots | 28 (28–28) † | 35 (32–50) † |
| worker-local-slots | 28 (27–29) † | 35 (31–37) † |

### short_p99_us

| series | short_p99_us at 0.4 | short_p99_us at 0.7 |
| --- | --- | --- |
| plain-tokio | 452 (353–507) † | 1841 (1761–2550) |
| turul-tokio | 511 (476–6047) † | 2152 (1664–2347) |
| reference | 492 (417–1055) † | 1766 (1699–2430) |
| borrowed | **435 (392–563)** | 1594 (1510–1874) † |
| worker-local | 491 (417–526) † | **1587 (684–1639)** |
| borrowed-slots | 444 (389–508) † | 1609 (1331–2264) † |
| worker-local-slots | 489 (394–501) † | 1643 (1327–1741) † |

### short_p999_us

| series | short_p999_us at 0.4 | short_p999_us at 0.7 |
| --- | --- | --- |
| plain-tokio | 950 (765–1082) † | 3639 (3369–5081) † |
| turul-tokio | 1108 (1018–30682) † | 4318 (3210–4660) † |
| reference | 1093 (939–25764) † | 3339 (3202–4281) † |
| borrowed | **756 (703–11631)** | 2318 (2228–3134) † |
| worker-local | 818 (761–839) † | 2336 (1102–2627) † |
| borrowed-slots | 765 (703–847) † | **2295 (2023–4307)** |
| worker-local-slots | 804 (707–816) † | 2401 (1984–3008) † |

### control_p99_us

| series | control_p99_us at 0.4 | control_p99_us at 0.7 |
| --- | --- | --- |
| plain-tokio | 467 (400–542) † | 1972 (1754–2713) † |
| turul-tokio | 509 (470–4128) † | 2022 (1572–2180) † |
| reference | 536 (422–1110) † | 1750 (1706–2379) † |
| borrowed | **439 (381–523)** | **1542 (1482–1800)** |
| worker-local | 472 (409–526) † | 1567 (669–1643) † |
| borrowed-slots | 442 (370–480) † | 1554 (1319–2357) † |
| worker-local-slots | 470 (412–511) † | 1601 (1319–1738) † |

### control_p999_us

| series | control_p999_us at 0.4 | control_p999_us at 0.7 |
| --- | --- | --- |
| plain-tokio | 791 (701–1514) † | 3423 (3309–5160) |
| turul-tokio | 1174 (703–20520) † | 3961 (3327–4922) |
| reference | 1022 (881–23963) † | 3272 (3141–4105) |
| borrowed | **766 (651–8994)** | 2306 (2181–2698) † |
| worker-local | 777 (679–821) † | 2290 (1007–2441) † |
| borrowed-slots | 807 (704–903) † | 2276 (1786–4442) † |
| worker-local-slots | 767 (670–785) † | **2246 (1845–2533)** |

### heavy_p50_us

| series | heavy_p50_us at 0.4 | heavy_p50_us at 0.7 |
| --- | --- | --- |
| plain-tokio | 1050 (976–1099) † | 1070 (1045–1132) † |
| turul-tokio | 1075 (1045–1096) | 1108 (1027–1126) † |
| reference | 1059 (1025–1073) † | **1053 (1046–1123)** |
| borrowed | **1008 (995–1032)** | 1094 (1080–1117) † |
| worker-local | 1060 (1015–1102) † | 1096 (858–1098) † |
| borrowed-slots | 1039 (1000–1078) † | 1093 (1053–1174) † |
| worker-local-slots | 1070 (993–1090) † | 1100 (1047–1107) † |

## HTTP and open event streams

These HTTP figures are from an earlier harness and earlier code. The current comparison is [`http-comparison.md`](http-comparison.md).

Server and load in separate processes (server four workers, load eight on Tokio), medians of the runs with their range. Server CPU is cores over the load; CPU per request is cores divided by requests a second, and CPU per event is cores divided by events a second (every run delivers the same number of events within a small margin). Throughput is closed-loop. Instructions are the processor's count for the server's whole life (`time -l`) over the requests or events of the load, so they include the connections' set-up; the system time is its share of user and system time.

### Immediate, 1000 clients

| server | requests/s | server cores | CPU µs per request | against tokio | thousand instructions per request | system time | p99 ms | failed | RSS MiB |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| tokio | 189092 | 3.60 (3.57–3.64) | 19.0 | 1.00× | 47.6 | 75% | 13.6 | 0 | 31 |
| reference | 164510 | 4.03 (4.02–4.07) | 24.5 | 1.29× | 66.0 | 76% | 13.3 | 0 | 31 |
| borrowed | 164147 | 3.98 (3.97–4.03) | 24.2 | 1.27× | 66.0 | 76% | 6.7 | 0 | 31 |
| worker-local | 165023 | 4.04 (3.93–4.05) | 24.5 | 1.29× | 65.6 | 76% | 6.7 | 0 | 31 |
| borrowed-slots | 164396 | 4.00 (3.96–4.03) | 24.3 | 1.28× | 66.2 | 76% | 6.7 | 0 | 31 |
| worker-local-slots | 164539 | 4.01 (3.99–4.05) | 24.4 | 1.28× | 66.0 | 76% | 6.8 | 0 | 31 |

### Events, 1000 clients

| server | events/s | server cores | CPU µs per event | against tokio | thousand instructions per event | system time | event lateness p99 ms | failed | RSS MiB |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| tokio | 16664 | 0.37 (0.32–0.42) | 22.2 | 1.00× | 50.6 | 55% | 1.05 | 0 | 38 |
| reference | 16664 | 0.60 (0.43–0.76) | 36.0 | 1.62× | 88.7 | 57% | 0.42 | 0 | 37 |
| borrowed | 16664 | 0.66 (0.47–0.69) | 39.6 | 1.78× | 88.6 | 56% | 0.44 | 0 | 37 |
| worker-local | 16664 | 0.51 (0.45–0.72) | 30.6 | 1.38× | 85.1 | 59% | 0.43 | 0 | 37 |
| borrowed-slots | 16664 | 0.65 (0.43–0.7) | 39.0 | 1.76× | 88.1 | 56% | 0.41 | 0 | 37 |
| worker-local-slots | 16664 | 0.51 (0.44–0.69) | 30.6 | 1.38× | 87.2 | 58% | 0.43 | 0 | 37 |

### Where the CPU goes on open event streams

Each server runs alone with 1,000 open event streams; the kernel's per-thread user and system times are read over eight seconds (`benchmarks/concurrency/profile_events.sh` in the `turul-http` repository), and divided by the events delivered in that time. Microseconds of CPU for each event, the median of the runs, as user + system; the workers are the threads that run tasks, the reactor thread is `async-io`'s (the native backend's timers and sockets when no worker is parked in the reactor).

| server | workers µs/event | reactor thread µs/event | other threads µs/event | total µs/event | system share |
| --- | --- | --- | --- | --- | --- |
| tokio | 18.5 (8.7 + 9.9) | 0.0 (0.0 + 0.0) | 0.0 (0.0 + 0.0) | 18.6 | 53% |
| reference | 32.9 (15.3 + 17.6) | 1.2 (0.3 + 0.9) | 0.1 (0.0 + 0.0) | 34.2 | 54% |
| borrowed | 27.4 (11.9 + 15.5) | 1.2 (0.3 + 0.9) | 0.1 (0.0 + 0.0) | 28.6 | 57% |
| worker-local | 28.7 (12.7 + 16.0) | 1.2 (0.3 + 0.9) | 0.1 (0.0 + 0.0) | 29.9 | 57% |
| borrowed-slots | 35.2 (15.9 + 19.3) | 1.3 (0.3 + 1.0) | 0.1 (0.0 + 0.0) | 36.6 | 56% |
| worker-local-slots | 34.5 (15.6 + 18.9) | 1.2 (0.3 + 0.9) | 0.1 (0.0 + 0.0) | 35.8 | 56% |

## Experiment: waking the reactor only for an earlier timer

`async-io` 2.7.0's `insert_timer` calls the reactor's `notify` on every timer it registers, which is a `kevent` system call on the registering worker and a wake-up of the thread blocked in the reactor. The experiment (`benchmarks/concurrency/async-io-timer-notify.patch`, a patch to a scratch copy of the crate that the workspace does not use) notifies only when the new timer is earlier than the time the blocked reactor would wake by itself, and makes the reactor look at the queue again after arming. Each candidate below runs on both (`<candidate>+experiment` is the patched crate); the order of the servers rotates each run.

### Immediate, 1000 clients

| server | requests/s | server cores | CPU µs per request | against tokio | thousand instructions per request | system time | p99 ms | failed | RSS MiB |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| tokio | 189452 | 3.55 (3.54–3.58) | 18.7 | 1.00× | 47.2 | 74% | 14.1 | 0 | 31 |
| reference | 163979 | 4.01 (4–4.02) | 24.5 | 1.31× | 65.3 | 77% | 13.3 | 0 | 31 |
| reference+experiment | 163604 | 4.00 (3.98–4.01) | 24.4 | 1.30× | 65.0 | 77% | 13.4 | 0 | 31 |
| worker-local | 163894 | 3.97 (3.93–3.98) | 24.2 | 1.29× | 64.9 | 77% | 7.7 | 0 | 31 |
| worker-local+experiment | 164437 | 3.98 (3.96–4) | 24.2 | 1.29× | 64.9 | 77% | 7.5 | 0 | 31 |

### Events, 1000 clients

| server | events/s | server cores | CPU µs per event | against tokio | thousand instructions per event | system time | event lateness p99 ms | failed | RSS MiB |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| tokio | 16664 | 0.39 (0.39–0.4) | 23.4 | 1.00× | 50.8 | 52% | 1.34 | 0 | 38 |
| reference | 16664 | 0.54 (0.51–0.61) | 32.4 | 1.38× | 89.2 | 58% | 1.22 | 0 | 38 |
| reference+experiment | 16671 | 0.50 (0.42–0.57) | 30.0 | 1.28× | 81.5 | 59% | 0.60 | 0 | 38 |
| worker-local | 16671 | 0.60 (0.58–0.61) | 36.0 | 1.54× | 94.4 | 58% | 0.99 | 0 | 37 |
| worker-local+experiment | 16664 | 0.57 (0.44–0.59) | 34.2 | 1.46× | 84.0 | 58% | 1.17 | 0 | 37 |

### Where the CPU goes on open event streams

Each server runs alone with 1,000 open event streams; the kernel's per-thread user and system times are read over eight seconds (`benchmarks/concurrency/profile_events.sh` in the `turul-http` repository), and divided by the events delivered in that time. Microseconds of CPU for each event, the median of the runs, as user + system; the workers are the threads that run tasks, the reactor thread is `async-io`'s (the native backend's timers and sockets when no worker is parked in the reactor).

| server | workers µs/event | reactor thread µs/event | other threads µs/event | total µs/event | system share |
| --- | --- | --- | --- | --- | --- |
| reference | 29.5 (10.4 + 19.1) | 1.3 (0.2 + 1.0) | 0.1 (0.0 + 0.0) | 30.9 | 66% |
| reference+experiment | 24.6 (9.1 + 15.5) | 1.4 (0.3 + 1.1) | 0.1 (0.0 + 0.0) | 26.1 | 64% |
| worker-local | 31.4 (11.0 + 20.5) | 1.6 (0.3 + 1.3) | 0.1 (0.0 + 0.1) | 33.1 | 66% |
| worker-local+experiment | 28.1 (10.3 + 17.8) | 1.8 (0.4 + 1.5) | 0.1 (0.0 + 0.0) | 30.0 | 64% |

Timers stay punctual: a 1 ms timer fires 0.257 ms late without the patch and 0.258 ms with it (`timer_accuracy`, six workers, five processes each).

## Limits

- One host (macOS, Apple M5 Max, 18 cores); no Linux, no Lambda, and a 2 to 18 worker range. The kernel's wake-up, timer and socket paths differ on Linux.
- Every cell runs on the multi-thread flavour. There is no current-thread data here.
- Five to seven fresh processes for each cell of the micro and scheduler studies, five runs for each HTTP cell, and five for the skew cells. An interval that overlaps another's does not show a difference, and the ordering of candidates the intervals do not separate is not established.
- Plain Tokio's channel is Tokio's own, so channel throughput is not a scheduler comparison. The Turul tokio backend and the native candidates share one channel.
- The HTTP load is closed-loop with one client process of eight workers on the same host; the skew study is open-loop with dispatch from one thread.
- Adaptive placement (thread-per-core, connections owned by a worker) is not built, so it is not in this matrix; class-aware scheduling and worker affinity are not built either (ADR-009 D3).
- The worker-identity experiment for reactor wake-ups (ADR-009 D7) is not run. The one reactor experiment here changes `async-io`, a dependency that the workspace does not patch.
- The tail and fairness data are the skew study's and the HTTP latency percentiles; the executor's own fairness tests (`crates/turul-rt-executor/tests/fairness.rs`) pass on every mode but are correctness tests, not measurements.
- No candidate is selected as the default by this document. The rule that would select one is ADR-009 D10, and the maintainer approves it.

