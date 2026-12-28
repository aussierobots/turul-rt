# Architecture and performance review, 2026-12-25

An independent review of `turul-rt` `cbcada4`, `turul-http` `482e6f7` and the branches `driver-shares-woken` (`e5e66ee`) and `steal-half` (`65353e8`), followed below by what was checked afterwards. The review is kept as received, less its instructions to working sessions. It records research and hypotheses; decisions are in the [ADRs](../adr/README.md) and results in [`performance-investigation.md`](performance-investigation.md).

## Checked afterwards

Confirmed against the sources: the single 1,024-event buffer for every poll; `max_io_events_per_busy_tick` stable in Tokio 1.55 and applying to the multi-thread runtime, with no lower limit by default; the same-binary Linux A/A results (ten pairs, `a2a` and `mcp-long` only, intervals of about 7 to 12 per cent even where point estimates agree within 1); held-stream delivery leaving out timer lateness; request loads measured by `oha`, which checks status only; a 16-CPU mask on the "unpinned" runs; executor queues unbounded against ADR-001; and the recomputed validation table.

Corrections and additions to the main hypothesis (bounding the events a busy poll takes):

- With short turns a cap would bind. Events per zero-timeout `epoll_wait` in the queue-wait and stage traces:

| Server, load | Mean | p99 | Calls over 8 | Busy-poll events beyond the eighth of their call |
| --- | ---: | ---: | ---: | ---: |
| native 7-task turns, A2A | 2.9 | 51 | 9% | 64% |
| native slots, 7-task turns, A2A | 3.0 | 49 | 10% | 62% |
| Tokio `event_interval` 7, A2A | 3.1 | 42 | 12% | 52% |
| native default turn, A2A | 14.6 | 99 | 34% | 77% |

- Tuned Tokio takes batches of much the same shape under the same 1,024 limit and has more of its wakes from busy polls. Batch size alone does not separate the two.
- It cannot explain the default turn's gap, where 3 per cent of wakes come from busy polls.
- On `mio-few` a busy look summons no standby worker, so events left behind would wait for the next look. The prototype on `bounded-busy-poll` summons one when a bounded look comes back full.
- A wait moved into the kernel is invisible to server-side probes: judge by client latency.

The table comes from [`trace-events-per-poll.py`](../../benchmarks/runtime-contract/traces/trace-events-per-poll.py) over the `*epoll.tsv` files in the queue-wait archive. The reports, scripts and probe patches of the three traces are in [`benchmarks/runtime-contract/traces`](../../benchmarks/runtime-contract/traces), and the raw files are listed in the `linux-*-archive.tsv` manifests beside it.

## The review

**Revisions reviewed:** `turul-rt cbcada4`, `turul-http 482e6f7`, and the two experimental branches `e5e66ee` and `65353e8`.

### Executive assessment

**The architecture is fundamentally sound. The performance investigation needs tighter experimental discipline, and I believe we have overlooked an important reactor scheduling mechanism.**

Turul native is already demonstrating genuine advantages over Tokio on specific agent workloads. We have also accumulated sufficient evidence to stop exploring several unsuccessful directions.

My principal findings are:

1. **The strongest remaining lead is controlling how many socket events a busy worker admits into its queue.** This is different from how frequently it checks sockets or how many tasks another worker steals.
2. The benchmark methodology can distinguish large differences, but several existing acceptance criteria are finer than the demonstrated measurement precision.
3. Native's CPU efficiency is competitive. The remaining problem is predominantly latency distribution and scheduling fairness.
4. Some experiments have been discarded too broadly, while others have been retained without sufficient evidence of value.
5. A scheduler rewrite is unjustified.

I would retain the architecture, freeze unrelated development temporarily and conduct three tightly controlled investigations.

---

## 1. What the latest evidence actually establishes

I independently recalculated the paired geometric-mean ratios from all **300 rows** in `linux-share-validate.tsv`, using the calculation documented in `linux-share.env:116–144`.

The reported headline figures agree with the underlying rows.

#### Native relative to stable Tokio with `event_interval=7`

Lower is better. Bold indicates a meaningful advantage.

| Workload | Metric | Native default | Slots + 7 tasks | Sharing prototype |
|---|---|---:|---:|---:|
| MCP 30k | CPU | 1.006 | 1.009 | 1.007 |
| MCP 60k | CPU | 1.006 | 1.010 | 1.004 |
| MCP 30k | Control p99 | **0.192** | **0.040** | **0.188** |
| MCP 60k | Control p99 | **0.150** | **0.091** | **0.144** |
| A2A 50k | Poll p99 | 1.315 | 1.969 | 1.206 |
| A2A 100k | Poll p99 | 1.362 | 1.922 | 1.244 |
| A2A 100k | Control p99 | 1.718 | 1.566 | 1.730 |
| A2A 100k | Held-stream p99 | 1.655 | **0.931** | 2.468 |
| Combined 100k | Control p50 | 4.938 | **0.999** | 4.805 |
| Combined 100k | Control p99 | **0.178** | **0.164** | **0.171** |
| Combined 100k | Held-stream p99 | 5.994 | 2.417 | 5.912 |

Source: `turul-http/benchmarks/rpc/results/linux-share-validate.tsv`, documented in `performance.md:631–650`.

#### How statistically convincing are these findings?

I also recalculated selected 95% intervals using the repository's paired log-ratio method.

| Measurement | Ratio | 95% interval | Assessment |
|---|---:|---:|---|
| Slots MCP control p99, 60k | 0.091 | 0.082–0.100 | Strong advantage |
| Slots combined control p99, 100k | 0.164 | 0.129–0.209 | Strong advantage |
| Slots A2A poll p99, 100k | 1.922 | 1.609–2.295 | Clear regression |
| Slots combined held-stream p99 | 2.417 | 2.039–2.864 | Clear regression |
| Sharing A2A held-stream p99 | 2.468 | 1.844–3.302 | Clear regression |

These differences are too large and consistent to dismiss as ordinary measurement noise.

**Turul has a real MCP scheduling advantage in the tested workload. It also has a real A2A tail-latency problem.**

These remain protocol-shaped benchmarks rather than migrated framework results.

---

## 2. The most important overlooked optimisation

### Bound the number of events processed by a busy reactor

This is my strongest new recommendation.

We have experimented with:

- How often a worker checks the reactor.
- Which worker receives awakened tasks.
- Whether another worker is summoned.
- Whether a worker steals one task or several.
- Which tasks receive queue priority.

I found no equivalent investigation into **how many readiness events a busy worker retrieves in one reactor poll**.

#### Current Turul implementation

In `crates/turul-rt-native/src/reactor.rs`:

- Line 19 sets `EVENTS_PER_TURN` to **1,024**.
- Line 72 constructs the event buffer.
- Lines 113–139 process the returned events.

In `driving.rs:449–456`, a busy worker performs a non-blocking reactor poll and wakes the resulting tasks.

That permits a busy worker to receive a large burst of runnable work while it already has outstanding work.

#### Relevant Tokio implementation

The locked version of Tokio, **1.55.0**, already contains a configuration mechanism called [`max_io_events_per_busy_tick`](https://docs.rs/tokio/latest/tokio/runtime/struct.Builder.html#method.max_io_events_per_busy_tick).

I checked the locally installed source at `tokio-1.55.0/src/runtime/builder.rs:2040–2089`.

Its documented purpose directly addresses our problem. A busy worker can limit how many I/O events it takes, leaving additional events available to subsequent reactor polls. An idle worker can retain a larger event capacity.

The Linux [epoll documentation](https://man7.org/linux/man-pages/man7/epoll.7.html) also explicitly discusses starvation and fairness when processing readiness events.

**Important qualification:** Tokio's default busy limit follows its normal event limit. The existence of this feature does not establish that Tokio is currently winning because it uses a smaller limit.

It does establish that this is a recognised scheduling problem with relevant prior art.

#### Why this is different

```text
Current investigation

Socket readiness
       ↓
Worker collects available events
       ↓
Tasks enter the worker's queue
       ↓
Try to redistribute already queued work


Proposed investigation

Socket readiness
       ↓
Busy worker takes a bounded batch
       ↓
Remaining events stay available for subsequent polls
       ↓
Measure queue growth and latency
```

The sharing prototype moved work after collecting it. A bounded busy poll could prevent excessive queue growth earlier.

Before implementing this, determine whether existing busy polls actually retrieve enough events for such a limit to matter.

---

## 3. Architecture review — following one request

| Stage | Implementation and evidence | Assessment | Verdict |
|---|---|---|---|
| **1. Socket readiness** | `driving.rs:435–456`, `reactor.rs:113–139`, `readiness.rs:45–92` | Worker-driven edge-triggered readiness is reasonable. Poll frequency and event batch size interact. | **Investigate batch size** |
| **2. Wake and queue placement** | `executor/src/lib.rs:252–283,324–346` | Local placement improves locality. Bursts can concentrate runnable work. Sharing helps some metrics and damages others. | **Keep local placement** |
| **3. Stealing and idle workers** | `executor/src/lib.rs:350–387,456–464`, `idle.rs:192–222` | Existing stealing takes one runnable. Load imbalance is plausible, although the trace doesn't establish that idle capacity was available. | **Complete steal-half experiment** |
| **4. Turn length and fairness** | `executor/src/turn.rs:56–130`, `executor/src/lib.rs:1392` | Short turns reduce readiness delay but can increase subsequent queueing. Bounded preference is sensible. | **Keep configurable** |
| **5. Task wrapper** | `core/src/handle.rs:141–190`, `task.rs:332–444` | Ownership, cancellation and context management have necessary costs. Current HTTP CPU results provide little justification for further abstraction removal. | **Keep** |
| **6. Timers and cancellation** | `native/src/lib.rs:848–850`, `core/src/cancel.rs:141–157` | External timer thread remains a possible contributor to stream latency. Cancellation has a separate recursive traversal risk. | **Measure selectively** |
| **7. Socket adapters** | `native/src/net.rs:453–552`, `turul-rt/src/net.rs:253–275` | Readiness, partial reads and closing are explicitly handled. I found no evidence that vectored-write changes would resolve the current deficit. | **Keep** |
| **8. HTTP and SSE** | HTTP `hyper/server.rs:225–287,334–397`, RPC harness `src/lib.rs:566–584` | Common HTTP architecture across runtimes is appropriate. Stream measurement currently excludes one important delay. | **Correct measurement** |
| **9. Facade and configuration** | RT ADR-013 D7/D11, `native/src/lib.rs:411–600` | Configuration is resolved at runtime construction. Macro expansion and builder selection are outside the request hot path. | **Keep** |

#### Correctness considerations

I found no new demonstrated runtime correctness failure requiring a rewrite. There are, however, several areas that remain insufficiently proven:

- Fairness under sustained runnable-queue growth.
- Reactor ownership changes coinciding with cancellation and shutdown.
- Tasks stolen concurrently with executor closure.
- Deep cancellation-token trees, where `cancel_inner()` recursively visits children.
- Memory growth under overload, given the unbounded executor queues.

The latter two deserve separate correctness tracking, independently of performance experiments.

---

## 4. The three most likely bottlenecks

### 1. Reactor admission versus worker queue capacity

**Confidence: high that the interaction exists, medium that bounding events fixes it.**

The Linux queue investigation recorded:

| Metric | Native default | Tasks 7 | Slots 7 | Tokio |
|---|---:|---:|---:|---:|
| Wakes from busy reactor checks | 3% | 64% | 65% | 79% |
| Wake-to-poll p99 | 300 µs | 491 µs | 546 µs | 359 µs |
| Intervening tasks in slowest 1% | 55 | 108 | 117 | 81 |

Source: `performance-investigation.md:682–690` and the external `queue-wait-2026-12-25/code/report.md`.

A significant detail from the underlying report is that the HTTP connection-serving task accounts for approximately **97–99% of the slowest wake-to-poll observations**.

That makes scheduling of connection tasks the highest-priority investigation.

However:

- Intervening tasks are not equivalent to queue depth at wake.
- The trace does not establish whether another worker was idle.
- The measurements describe a masked CPU configuration, while some comparison results use different placement conditions.

**Next experiment:** measure event batch sizes, local queue depth immediately before and after a busy reactor poll, and the number of idle workers at that moment.

---

### 2. Work distribution and stealing efficiency

**Confidence: medium.**

The trace reports that approximately 31–32% of slow-tail tasks moved away from the waking worker under short turns, compared with 59% on Tokio.

This suggests a potentially meaningful difference in work distribution.

Tokio's documented multi-thread scheduler uses bounded worker-local queues, a next-task slot, work stealing and dynamic global-queue inspection. It steals approximately half of another worker's local queued work. [Tokio scheduler documentation](https://docs.rs/tokio/latest/tokio/runtime/index.html)

Turul already implements several of these concepts.

The prototype at `65353e8`, `executor/src/lib.rs:383–418`, implements stealing up to half the victim's remaining workload, capped at 32.

One caveat is that this implementation repeatedly pops and pushes individual tasks. It does not provide the same bulk-transfer cost as a specialised work-stealing deque.

Therefore, a disappointing result would establish that **this implementation** did not help. It would not settle every possible batch-stealing design.

The classic [Blumofe and Leiserson work-stealing research](https://doi.org/10.1145/324133.324234) supports load balancing for structured parallel computation. Its theoretical guarantees do not directly establish lower tail latency for persistent asynchronous HTTP connections.

**Next experiment:** finish the already authorised prototype and correlate actual successful steals with reduced queue wait and unchanged CPU cost.

---

### 3. Turn frequency and idle-worker coordination

**Confidence: high that this affects latency, medium regarding the residual cause.**

Short turns clearly improve responsiveness.

From HTTP `performance.md:616–627`:

| Configuration | Combined control p50 | Combined control p99 |
|---|---:|---:|
| Native default | 164 µs | 1,330 µs |
| Native 7 tasks | 56 µs | 1,863 µs |
| Native adaptive 50 µs | 61 µs | 1,733 µs |
| Tokio default | 83 µs | 7,935 µs |
| Tokio interval 7 | 34 µs | 8,114 µs |

The problem is that the median improvement comes with a measurable native tail-latency penalty.

The research literature supports treating scheduling latency and resource efficiency together. [Shenango, NSDI 2019](https://www.usenix.org/conference/nsdi19/presentation/ousterhout) demonstrates the importance of rapid resource allocation for latency-sensitive workloads, although its architecture and networking assumptions differ considerably from Turul.

The earlier investigation into wake-ups and CPU sleep states reasonably deprioritises processor sleep as the primary median explanation. It does not eliminate tail effects.

**Next experiment:** only after the preceding two, compare existing reactor drivers at the same turn length and wake policy, while recording worker availability. Avoid introducing another watcher design without evidence.

---

## 5. Which policy should we use when?

These recommendations are for continued validation. They do not authorise default changes.

| Workload | Leading configuration | Strength | Limitation |
|---|---|---|---|
| MCP with long non-yielding tools | `worker-local-slots`, `tasks:7` | Exceptional control responsiveness, competitive CPU | Confirm against workload-specific tuned Tokio |
| MCP with yielding tools | Existing short-turn candidates | Responsive I/O scheduling | Earlier advantage diminished when Tokio was tuned |
| A2A with persistent streams | No qualifying profile yet | Sharing improves poll latency; slots improve held-stream delivery at 100k | Neither consistently protects control and poll tails |
| Combined A2A/MCP | `worker-local-slots`, `tasks:7` | Strong control latency and competitive CPU | Held-stream delivery and some other limits fail |
| Lightweight HTTP | `worker-local-handoff`, `mio-few` | Good CPU efficiency | No established general throughput advantage |
| Browser/WASI | Host event loops | Portable application contract | Native scheduling policies do not apply |

#### Particularly important for MCP

The implementation of `mixed-compute` currently represents a different configuration from the strongest measured MCP candidate.

ADR-009:179 describes the development default with a modified second-wake setting.

The evidence at HTTP `performance.md:591–594,646–649` supports investigating slots with short turns instead.

**Do not promote the current `mixed-compute` preset simply because a different native configuration passes the workload.**

---

## 6. Problems with the investigation method

### A. Linux A/A testing does exist

The claim that there has been no same-binary Linux A/A comparison is incorrect.

I found:

- `benchmarks/rpc/results/linux-aa.tsv`
- `benchmarks/rpc/results/linux-aa-250k.tsv`
- `docs/plans/performance.md:13–15`

The older Linux A/A study reported:

| Measurement | Same-server variation |
|---|---:|
| CPU/request | Within 0.3% |
| A2A p99 at 165k | Approximately 1% |
| Control p99 at 165k | Approximately 5% |
| A2A p99 at 250k | Up to 16% |
| A2A p99 at 330k | Up to 57% |
| MCP control p99 | Ratios of 0.57 and 1.17 at different loads |

What we lack is an A/A study for the **current persistent-stream and combined workloads**.

That distinction is important.

### B. The gate can reject equivalent implementations

Current ADR-001 criteria require:

- CPU within 3%.
- Every relevant p50 and p99 within 5%.
- At least one statistically supported advantage exceeding 5%.

The goal is reasonable. The current method counts point estimates exceeding thresholds, even when uncertainty is larger than the permitted regression.

In the sharing study, for example, the slots configuration exceeded 16 limits, but only 11 intervals were entirely beyond their respective limits.

HTTP `performance.md:649` explicitly identifies a case where **one microsecond** causes a failure.

I recommend retaining the targets and introducing three statistical outcomes.

| Outcome | Rule |
|---|---|
| PASS | Upper confidence bound meets the permitted regression |
| FAIL | Lower confidence bound exceeds the permitted regression |
| INCONCLUSIVE | Interval overlaps the threshold |

Apply this to predeclared metrics, using independent paired runs as the observations. Establish an absolute timing tolerance for extremely short measurements from the A/A study before introducing it.

Do not silently relax a criterion after observing a failure.

### C. The timing intervals do not completely align

In `turul-http/benchmarks/rpc/ceiling.py`:

- Lines 305–312 select recorded requests after warm-up.
- Lines 595–600 collect server CPU and operation counters.
- Lines 610–625 assemble the results.

The CPU interval finishes approximately half a second before the configured run ends. The latency query has a warm-up cutoff without the corresponding upper cutoff.

This does not invalidate all comparisons. It does mean the figures do not describe precisely the same observation interval.

Correct it before claiming small performance margins.

### D. Held-stream delivery excludes timer lateness

This is a significant methodological finding.

In `benchmarks/rpc/src/lib.rs:570–579`, the server:

1. Calculates the next event deadline.
2. Sleeps until that deadline.
3. Creates the event with a timestamp.
4. Sends it.

The receiving client measures delivery using that timestamp at lines 1766–1778.

Consequently, an event scheduled for 100 ms that wakes at 110 ms and arrives at 111 ms is recorded as approximately **1 ms delivery**, despite arriving **11 ms after its scheduled time**.

We should measure all three:

- Scheduled deadline to actual producer wake.
- Producer wake to client receipt.
- Scheduled deadline to client receipt.

This would reveal whether timer scheduling, task execution or transport is delaying persistent streams.

### E. Correctness verification differs between harnesses

The `oha` request path at `ceiling.py:273–301` checks connection errors and response status.

That path alone cannot establish that each successful JSON-RPC response contains the correct semantic result.

The dedicated RPC harness has stronger validation, including event sequence checking.

Keep the fast measurement harness, but require a matching correctness run against each validated configuration. Avoid describing an HTTP status-only run as full RPC correctness evidence.

### F. Load generator and server share a machine

The Linux setup is substantially better than the earlier Mac arrangement:

- Separate processes.
- Separate CPU groups.
- Controlled affinity.
- Rotated execution order.

Nevertheless, the operating system, memory subsystem and loopback networking remain shared.

Another terminology correction is needed. The sharing study calls the setup **unpinned**, while `linux-share.env:2` says the four server workers are restricted to CPUs 0–3.

That means:

- Individually unpinned workers.
- Process-level CPU affinity still applied.

This is a valid experiment. It is not equivalent to unrestricted application execution.

Use consistent labels:

- `unrestricted`
- `cpu-mask`
- `worker-pinned`

### G. The traces materially perturb the workload

The external stage-trace report explicitly records:

- Instrumentation failing its validity threshold.
- A stamped load generator introducing approximately 1.1–1.7 ms median scheduling delays.
- Approximately 0.5% duplicate timestamps in one sample.
- Unattributed observations near the tail.
- A particularly unstable instrumented combined-load round.

The queue-wait report also acknowledges that the number of intervening polls does not directly measure queue depth.

The reports are valuable diagnostic evidence. They are insufficient for assigning the entire performance deficit to one component.

---

## 7. Should we simplify the scheduler architecture?

**Yes, eventually. I would simplify the supported configuration surface first.**

The premise that Turul is just a shared-queue scheduler is incomplete. It already has local queues, stealing, optional slots, bounded yielded-task preference and worker-driven reactor polling.

A more conventional work-stealing architecture would reproduce much of what exists today.

Go's [runtime scheduler](https://go.dev/src/runtime/proc.go) similarly combines local runnable queues, stealing, global work and network polling. These are established patterns.

#### Proposed classification

| Policy | Recommendation |
|---|---|
| `worker-local-handoff` | Keep — development baseline |
| `worker-local-slots` | Keep — strongest current MCP candidate |
| `worker-local` | Keep — diagnostic baseline |
| `worker-local-watched` | Experimental until independently justified |
| `worker-local-selective` | Experimental until independently justified |
| `borrowed`, `borrowed-slots` | Internal contract/comparison controls |
| `owned`, `owned-lending` | Remove from active performance search |
| `reference` | Comparison and compatibility only |
| `mio-few` | Keep |
| `mio` | Keep as a distinct reactor strategy |
| `mio-per-worker` | Suspend active investigation |
| `reactor` | Keep as portable/reference fallback |
| `park`, `reactor-home` | Retain as diagnostic controls pending simplification |
| `mio-few-share` | Do not merge on current evidence |
| `steal-half` | Await measurements |

The Linux owned-connection results at HTTP `performance.md:588–594` are particularly decisive. Some persistent-stream delivery tails were **47–135× worse**.

There is no justification for repeatedly screening those policies under the same conditions.

I would **not delete existing configurable options without your approval**, consistent with ADR-009 D10. There is a distinction between retaining an experiment and continually spending time validating it.

---

## 8. ADR drift and documentation findings

| Location | Finding | Recommendation |
|---|---|---|
| RT `CLAUDE.md:25` | Accepted contract ADRs coexist with Proposed governing and scheduling ADRs | Acceptable if normative ownership is explicit |
| RT ADR-001:502 | Every queue is supposed to have a configured bound | Reconcile with unbounded executor queues at `executor/src/lib.rs:1020–1036` |
| RT ADR-001:569–583 | Point-estimate gates and confidence intervals lack an explicit inconclusive outcome | Define statistical decision rules |
| RT ADR-001:583 | Qualification calls for both placements | Latest sharing validation uses CPU-mask execution only |
| RT ADR-009:162–166 | Development and final defaults are distinguished, but candidate retention remains broad | Define supported, experimental and comparison-only classifications |
| RT ADR-009:177–180 | `mixed-compute` candidate differs from strongest tested configuration | Keep candidate status explicit |
| RT `park-review.md:38–39` | Says yielded-task and ownership ingredients were screened without HTTP only | Stale following HTTP `performance.md:573–629` |
| HTTP `performance.md:547–551` | Historical configuration selection changed after screening | Retain historical disclosure and freeze future rules |
| HTTP `linux-share.env:8–14` | Ranking rule changed after results were seen | Treat selection as exploratory, preserve fresh validation |
| HTTP `performance.md:648–649` | Computing-task latency excluded from qualification | Add a workload-completion and starvation safeguard |
| RT `performance-investigation.md:608` | Earlier proposed driver experiment remains described as next work | Cross-reference completed experiment at lines 678–690 |

#### Published research

The repository relies overwhelmingly on its own implementation experiments and measurements. I found no indexed academic citations in the reviewed RT documentation using the usual DOI, USENIX, ACM or arXiv references.

That is worth improving selectively.

Relevant research and prior art include:

- [Tokio runtime scheduling](https://docs.rs/tokio/latest/tokio/runtime/index.html) — local queues, stealing, fairness and driver polling.
- [Tokio busy I/O event limits](https://docs.rs/tokio/latest/tokio/runtime/struct.Builder.html#method.max_io_events_per_busy_tick) — directly applicable to the current investigation.
- [Blumofe and Leiserson — Scheduling Multithreaded Computations by Work Stealing](https://doi.org/10.1145/324133.324234) — theoretical basis for stealing.
- [Shenango — Achieving High CPU Efficiency for Latency-sensitive Datacenter Workloads](https://www.usenix.org/conference/nsdi19/presentation/ousterhout) — resource allocation and tail latency.
- [Linux epoll](https://man7.org/linux/man-pages/man7/epoll.7.html) — edge-triggered readiness and starvation considerations.

Research provides justification for hypotheses. Our application-level measurements should continue to decide adoption.

---

## 9. The next three experiments — in order

I would explicitly restrict the next investigation to these three.

### Experiment 1 — Establish measurement precision

**Owner:** turul-http-oats  
**Time box:** 20–30 minutes.

- Run identical-binary A/A comparisons on current A2A-live and combined workloads at 100k.
- Five paired rounds initially.
- Record actual achieved load and errors.
- Separate producer timer lateness from held-stream delivery.
- Align CPU and latency observation windows.
- Distinguish CPU-mask from individually pinned execution.

**Stop condition:** identify which metrics can reliably distinguish 3–5% changes. Mark the remaining metrics inconclusive at that precision.

### Experiment 2 — Finish steal-half validation

**Owner:** turul-rt-oats  
**Time box:** 30–45 minutes.

Compare existing single-steal behaviour against the branch implementation using the same scheduler, turn and reactor.

Measure:

- Successful steals.
- Tasks transferred.
- Local queue depth when readiness events arrive.
- Idle-worker availability.
- Wake-to-run latency.
- A2A application-level poll and control p99.

**Continue only if** the change reduces a preselected A2A p99 by at least 10%, preserves correctness and stays within the CPU limit.

Otherwise archive the result and close that experiment.

### Experiment 3 — Bounded busy-reactor admission

**Owner:** turul-rt, validated by turul-http-oats  
**Time box:** 45 minutes implementation, 30 minutes screening.

First establish the actual distribution of events returned by busy reactor polls.

If large batches are present, prototype:

- Existing idle-worker capacity unchanged.
- Busy-worker event capacities of 8 and 32.
- Existing `tasks:7` configuration.
- Existing `mio-few` driver.
- No other policy changes.
- Equivalent Tokio configuration included if accessible through its stable builder.

The implementation must preserve readiness events, shutdown, cancellation and fairness.

**Stop condition:** reject the hypothesis if busy batches rarely exceed the proposed limits, or if the prototype does not reduce queue growth and application-level tail latency.

No new reactor or scheduler architecture is required for this experiment.

---

### Final assessment

| Area | Assessment |
|---|---|
| Architecture | Sound |
| Runtime abstraction | Justified |
| Configuration model | Strong |
| MCP performance | Demonstrated workload-specific advantage |
| A2A performance | Unresolved |
| CPU efficiency | Competitive |
| Experimental methodology | Needs tightening |
| Need for scheduler rewrite | No |
| Need for unsafe Rust | No |

**We haven't lost the architectural direction. We have allowed the investigation to become too broad.**

The most valuable next step is establishing whether we are admitting more ready work into busy workers than they can service efficiently.

That is a specific, measurable hypothesis supported by existing evidence and mature runtime prior art.

#### Verification limitations

I reviewed the pinned source, relevant ADR sections, measurement scripts, external trace reports and both prototype diffs. I independently recomputed the latest paired results. I did not extract the large raw trace archives, reproduce the probes, run builds, execute benchmarks or modify either repository. The steal-half results remain pending.

# Second review, 2026-12-26

A second independent review, of `turul-rt` `643416e` and `turul-http` `166a317`, with what was checked afterwards first.

## Checked against the sources

- The medians of its section 3 are reproduced from the committed rows, to within a microsecond of rounding.
- Held streams on `combined-100k` under the mask: created to read, p99 862 against 23 µs; due to read, 2,646 against 11,310 µs. The harness dropped events still undelivered at the end of its window, fixed in `turul-http` `525ff28`.
- Tokio's `max_io_events_per_busy_tick` is stable, and was not run because `turul-rt-tokio` had no setting for it (`linux-busy.env`). It has one now.
- The trace script discards `perf script`'s standard error and return code. The wake-time analysis checks both.
- Both interval methods are in use. ADR-001 now says which is used where.

## Where this repository differs from the review

- A framework's quota cannot keep cancel and status working under an HTTP handler limit: the quota runs inside the handler, after the limit has refused. They get through by a second server, or by a predicate on the request head.
- The number of name lookups waiting is not bounded. A waiter is part of a task already accepted, so a bound fails its connect and saves little memory. It is put to the maintainer (ADR-001, Open questions).
- The task limit is proposed as `max_reserved_tasks`, not `max_admitted_tasks`: "admission" already names a scheduler setting.
- Which time a held stream is judged from is not changed after seeing which runtime each favours. It is put to the maintainer before the next campaign.

## The review as received

### Independent architecture review — 26 December

Overall verdict: the architecture is sound, but the performance investigation needs tightening. I would continue development with the existing architecture, retain configurability and hold off parking or selecting a final scheduler.

The most important finding is that we have been optimising individual scheduling mechanisms without adequately measuring why runnable work waits when CPU capacity is available.

I reviewed turul-rt at 643416e and turul-http at 166a317, including source, ADRs, benchmark harnesses, committed Linux results and scheduler trace analysis. Both revisions have green hosted workflows.

#### 1. Findings by severity

| Severity | Finding | Recommendation |
|---|---|---|
| High | A2A tail latency remains materially worse than tuned Tokio. | Investigate worker placement and wake-up behaviour before further scheduler changes. |
| High | Held-stream measurement can reverse the apparent performance winner depending on when timing begins. | Establish end-to-end latency as the primary application metric. |
| High | HTTP has no write-progress timeout. Slow readers can exhaust connection capacity. | Add configurable write-stall protection. |
| High | Native DNS creates unbounded operating-system threads. | Introduce bounded admission before framework migration. |
| High | The current statistical precision cannot reliably establish every 3–5% performance criterion. | Preserve the targets, improve measurement and distinguish inconclusive results. |
| Important | TLS shutdown may consume the entire grace period on silent connections. | Reproduce and fix if confirmed. |
| Important | Admission proposals leave significant resource consumption unbounded by default. | Amend both proposals. |
| Important | Hosted HTTP CI tests an older runtime revision. | Verify the current pair together. |
| Important | Research candidates are accumulating without consistent retention criteria. | Distinguish supported policies from experimental controls. |
| Positive | Iterative cancellation addresses a genuine process-aborting defect. | Keep the fix. |


#### 2. Architecture, stage by stage

| Stage | Assessment | Verdict |
|---|---|---|
| Socket readiness | The mio implementation correctly separates busy polling from blocking waits. Readiness tracking protects against stale observations. | Keep |
| Reactor ownership | Short turns improve responsiveness. Busy-event caps help under particular CPU placements. | Keep configurable |
| Wake-up and queue placement | Newly runnable work can accumulate on a busy worker while other workers are available. | Investigate first |
| Work stealing | Half-stealing has failed to demonstrate a consistent advantage. | Close experiment |
| Scheduling turns | Seven-task turns recover substantial median latency, with workload-dependent tail costs. | Keep configurable |
| Task abstraction | No recent evidence establishes wrapper overhead as the principal HTTP bottleneck. | Keep |
| Timers | Independent async-io timers remain a plausible source of interference. | Measure before replacing |
| Cancellation | Iterative traversal removes deep-chain recursion. | Keep |
| Socket adapters | Backend-independent contracts remain appropriate. | Keep |
| HTTP and SSE | Strong separation from runtime policy. Resource limits and stalled connections need attention. | Improve |
| Configuration | Facade, macro, builder and separate core contract remain appropriate. | Keep |

##### Source evidence

- Reactor polling and wake-up — turul-rt-native/src/driving.rs:409–425,464–514.
- Event processing — turul-rt-native/src/reactor.rs:117–145.
- Readiness — turul-rt-native/src/readiness.rs:45–92.
- Queue placement and stealing — turul-rt-executor/src/lib.rs:252–283,350–387.
- Turn enforcement — turul-rt-executor/src/turn.rs:94–130.
- Task wrapper — turul-rt-core/src/task.rs:400–444.
- Runtime handle — turul-rt-core/src/handle.rs:141–190.
- Timer implementation — turul-rt-native/src/lib.rs:877.
- Socket handling — turul-rt-native/src/net.rs:453–522.

The architecture does not justify a scheduler rewrite, another abstraction layer, unsafe Rust or replacing the current macro system.


#### 3. What the Linux results actually demonstrate

I independently recomputed selected medians from the committed TSV files. These are medians of individual runs, rather than the reports' paired geometric ratios.

##### A2A with persistent streams, 100,000 requests/s

Four-worker CPU mask, latency in microseconds.

| Configuration | Poll p99 | Control p99 |
|---|---:|---:|
| Native default | 448 | 295 |
| Hand-off, seven-task turns | 576 | 414 |
| Hand-off, seven-task turns, cap 32 | 363 | 267 |
| Tuned Tokio | 316 | 188 |

The cap is a genuine improvement over uncapped short turns. Native still trails tuned Tokio.

##### Same workload, individually pinned workers

| Configuration | Poll p99 | Control p99 |
|---|---:|---:|
| Native default | 405 | 307 |
| Hand-off, seven-task turns | 338 | 219 |
| Hand-off, cap 32 | 328 | 249 |
| Tuned Tokio | 298 | 172 |

Pinning substantially reduces the advantage of the cap.

##### MCP long-running handlers, 60,000 requests/s, pinned

| Configuration | Control p99 |
|---|---:|
| Native default | 1.682 ms |
| Worker-local-slots, seven-task turns | 0.775 ms |
| Worker-local-slots, cap 32 | 0.799 ms |
| Tokio, event interval 7 | 12.071 ms |

This remains an extremely promising result for the workloads we care about. It does not establish superiority over every workload-specific Tokio configuration.

Evidence: turul-http/benchmarks/rpc/results/linux-busy-validate-{handoff,slots}-*.tsv and docs/plans/performance.md:687–709.

##### Recommended policy direction

| Workload | Current leading approach |
|---|---|
| MCP with expensive, non-yielding tools | Worker-local-slots with short turns |
| Combined A2A and MCP | Short turns, with slots worth retaining |
| A2A persistent streams | No qualified winner yet |
| General application default | Retain current development default |
| Browser and WASI | Host-specific execution policies |

This reinforces the original configurable-framework design.


#### 4. The biggest research opportunity — worker migration

The scheduler trace is the most interesting outstanding evidence.

| Linux scheduler behaviour | Native | Tokio |
|---|---:|---:|
| Worker migrations/s | 1,657 | 190 |
| Worker wakes/s | 22,312 | 19,642 |
| Another worker's wakes resulting in migration | 5.0% | 0.6% |
| Worker preemptions/s | 792 | 74 |
| Time sharing a CPU with another runnable worker | 3.41% | 0.67% |

Source: benchmarks/runtime-contract/traces/sched-trace/an.txt.

The number of wakes alone does not explain this difference.

##### What I think we may have missed

1. The state of the target CPU when a worker is woken.

Linux considers the waking CPU, previous CPU, cache locality and idle capacity when choosing placement. Different wake-up sequences can produce different placement decisions even with similar total wake counts.

Linux scheduler implementation — wake affinity

2. Native has multiple overlapping wake-up mechanisms.

The executor maintains idle-worker wakers, while the reactor maintains its own standby workers. Both can request progress. The timer thread introduces another source.

- turul-rt-executor/src/idle.rs:64
- turul-rt-native/src/driving.rs:409–425
- turul-rt-native/src/driving.rs:475–514

Tokio also uses a last-in-first-out sleeper list. Simply changing the order of native's idle-worker selection is therefore insufficiently justified.

3. Migrations may be a symptom.

The trace attributes 75.8% of native's shared-CPU time to wakes that did not migrate the worker. Linux may subsequently migrate workers to correct an earlier placement imbalance.

Optimising migration counts directly could make responsiveness worse.

##### The single next experiment

Time box: 45 minutes. Analyse existing scheduler traces on oats before collecting anything else.

For native and Tokio, classify each worker wake by:

- Waker CPU and previous worker CPU.
- Whether the previous CPU already had a runnable worker.
- Time the target worker had been asleep.
- Destination CPU and time until execution.
- Whether another eligible CPU was idle.
- Whether the wake originated from an executor worker, reactor worker or timer thread, where distinguishable.

Compare matched conditions between runtimes.

Stop condition: if conditioning on CPU occupancy and sleep duration removes most of the migration difference, investigate native's wake timing and worker selection. If it persists, investigate the kernel's placement decisions and wake topology. If existing traces cannot distinguish these conditions reliably, specify one minimal follow-up capture.

Do not implement another scheduling policy yet.

##### Trace reliability

traces/sched-trace/an.py:43–51,63,82–97 uses a 50 µs attribution window and inferred worker states. It discards perf script stderr and does not check its return code.

Consequently, the migration counts are useful evidence, but the attribution percentages remain estimates. Check lost events and sensitivity to the attribution window.


#### 5. Performance evaluation — changes needed

##### A. The same-binary A/A study has been done

Confirmed. I checked the Linux A/A files for both CPU-masked and pinned runs.

The resulting precision is summarised in turul-http/docs/plans/performance.md:660–665.

| Workload | Can reliably resolve 3–5% differences? |
|---|---|
| CPU/request | Generally yes |
| A2A selected median latencies | Sometimes |
| A2A tail latency | Frequently inconclusive |
| Combined tail latency | Generally no |

The new pass/fail/inconclusive approach in RT ADR-001:597–617 is correct.

However, requiring every one of 73 ratios to demonstrate equivalence independently makes qualification exceptionally difficult when many metrics are noisy.

Keep the limits. Separate primary qualification metrics from diagnostic metrics before running the next campaign. Require no demonstrated material regression in the secondary metrics.

Do not retrospectively redefine success.

##### B. Held-stream latency is measuring two different things

This is particularly important for A2A.

I checked the producer timestamps and receiver calculation in benchmarks/rpc/src/lib.rs:571–583,1710–1715,1778–1793.

For combined workloads under the CPU mask, the linux-wake-cpu-mask.tsv medians are:

| p99 measurement | Native cap 32 | Tokio e7 |
|---|---:|---:|
| Event created to received | 862 µs | 23 µs |
| Event due to received | 2,646 µs | 11,310 µs |

Depending on the metric, native appears approximately 37 times worse or four times better.

My recommendation

- Primary application metric: scheduled due time to receipt, for periodically generated updates.
- Primary transport metric: event creation to receipt, for externally generated updates.
- Diagnostic: timer lateness and queueing separately.

Both application patterns occur in A2A and MCP. Neither measurement should disappear.

I would also check measurement-window boundaries. follow_one stops at the end of the window and includes events according to their creation timestamp. Delayed events outstanding at the end can be omitted. Count expected, produced, received and outstanding events explicitly.

##### C. CPU placement needs separate qualification

Use three categories:

| Placement | Purpose |
|---|---|
| Unpinned worker threads within an isolated server CPU mask | Primary representative Linux comparison |
| Individually pinned workers | Architecture and locality diagnosis |
| Ordinary unrestricted execution | Deployment realism and regression checks |

The unrestricted comparison should still isolate the load generator from the server wherever possible.

Do not choose the placement retrospectively according to which runtime wins.

##### D. Equally tuned Tokio

Tokio 1.55 provides max_io_events_per_busy_tick. This directly overlaps the native busy-event experiment.

I found the option in the locked Tokio source at runtime/builder.rs:2088. I did not find evidence that the equivalent Tokio setting was included in the HTTP validation campaign.

Tokio runtime builder documentation

That remains a gap in claiming equally tuned comparisons.

##### E. HTTP response correctness

turul-http/benchmarks/rpc/ceiling.py:291–312 checks HTTP statuses and errors for the oha workload. It does not establish semantic correctness of every returned JSON-RPC response.

Retain the independent response-validation harness. Make correctness a prerequisite for performance qualification and record which measurement arms checked response contents.


#### 6. Admission limits — recommended amendments

I agree with the decision to avoid bounding scheduler run queues directly. Dropping or blocking a wake-up can break accepted work, cancellation or cleanup.

I disagree with leaving nearly every admission limit disabled without a documented resource policy.

##### Ownership

| Limit | Owner | Recommendation |
|---|---|---|
| Worker threads | turul-rt | Configurable |
| Application task permits | turul-rt | Configurable, explicit reservation |
| Scope task permits | turul-rt | Configurable |
| DNS concurrency | turul-rt | Bounded by default |
| Blocking work | turul-rt | Bound thread count and waiting work |
| HTTP connections | turul-http | Retain configurable 1,024 default |
| Concurrent HTTP handlers | turul-http | Add optional independent limit |
| Persistent streams | turul-http | Configurable, documented headroom |
| TLS handshakes | turul-http | Connection limit plus handshake deadline initially |
| Outbound connections | turul-http | Global and per-authority limits |
| Agent tasks and tool execution | A2A/MCP | Framework-specific quotas |

##### max_application_tasks

Approve the reservation model with clearer semantics.

RuntimeHandle::try_reserve() should acquire a permit before accepting externally initiated work. Ordinary spawn retains its existing contract.

Consider naming the limit max_admitted_tasks to make its coverage explicit.

A permit must survive until the actual work is destroyed, including cancellation, panic and shutdown.

##### max_handlers

I would amend HTTP ADR-005 to include it.

1,024 open connections and 32 concurrent expensive handlers are entirely legitimate independent requirements.

HTTP can enforce generic concurrency limits without inspecting JSON-RPC methods. Frameworks retain responsibility for protecting cancellation and control traffic through separate quotas or reserved capacity.

##### DNS

turul-rt-native/src/net.rs:432–447 creates a thread per lookup.

Approve the proposed initial ceiling of 64 as a provisional configurable safety limit. The permit must remain held until the blocking resolver exits, even if its caller is cancelled.

Bound the waiting population as well. Limiting active threads alone still permits unbounded pending work.

Verdict: RT ADR-001 admission proposal and HTTP ADR-005 should remain Proposed pending these amendments.


#### 7. Correctness review

##### Cancellation — fixed appropriately

turul-rt-core/src/cancel.rs:93–102,155–180

The implementation now:

- Iteratively releases parent ownership using Arc::into_inner.
- Iteratively traverses descendants during cancellation.
- Releases the child-list mutex before notifying waiters.

The deep-chain tests are at tests/token_api.rs:113–154.

One qualification: the 100,000-token tests use 40 tokens under Miri. Loom excludes the production Drop implementation. Both limitations are legitimate, but the evidence should describe them precisely.

Keep the fix and the ADR-002 amendment.

##### HTTP stalled writes — high priority

turul-http/src/hyper/server.rs:283–302,334–396

The request deadline does not provide a general response-write deadline.

Add configurable write-progress timeout semantics. Reset the timeout on actual progress so that healthy, long-lived SSE connections remain valid.

##### Silent TLS shutdown — high priority

turul-http/src/tls.rs:89–107,155–161

TLS flushing can involve completing the pending handshake. The server initiates graceful shutdown through Hyper.

This is a credible shutdown problem from inspection. It remains unconfirmed until a failing test demonstrates it.

##### HTTP frame and event limits

HTTP ADR-001:195–204 and ADR-005:36 expose an important inconsistency.

The configured frame and SSE limits are not automatically applied by the Hyper transport paths. The individual channel or encoder controls them.

Clarify their ownership and remove misleading configuration semantics before accepting the admission ADR.


#### 8. ADR and research drift

| Area | Finding |
|---|---|
| RT ADR-001:502–530 | Resource-bound language is stronger than the current implementation. The proposed exemption for run queues is appropriate. |
| RT ADR-001:597–621 | Confirmation uses confidence intervals, while the document also references bootstrap intervals and HTTP summary.py:6–15,49 uses paired log-ratio t intervals. Define which method applies. |
| RT ADR-002 | Iterative cancellation amendment is consistent with the inspected implementation. |
| RT ADR-006 | Correctly distinguishes the reference implementation from the current development default. |
| RT ADR-009:84 | Busy-event cap is consistent with the implementation and appropriately experimental. |
| RT ADR-013:69,122 | Busy-event configuration exists in native Options, but lacks the equivalent direct facade/macro setting. Record this distinction while experimental. |
| HTTP ADR-001:195–204 | Frame and SSE limit enforcement needs clarification. |
| HTTP ADR-005:62–80 | Handler limits are omitted despite being independently useful. |
| Cross-repository CI | HTTP ci/turul-rt.rev:1 points to db4632a, preceding cancellation and reactor changes. |

The earlier research remains relevant:

- Tokio scheduling architecture supports local queues, periodic I/O checks and bounded scheduling preferences.
- Linux epoll supports the fairness concerns behind bounded event processing.
- Shenango, USENIX NSDI supports investigating CPU allocation and latency together.

Work-stealing theory alone does not guarantee better network tail latency. The unsuccessful half-stealing experiment is consistent with that distinction.

The largest research gap now is interaction with the operating-system scheduler. Earlier work concentrated heavily on the Rust executor but considerably less on how its workers become runnable and are placed.


#### 9. What to stop doing

- Stop broad scheduler parameter sweeps without a specific causal hypothesis.
- Stop treating a noisy 3–5% difference as a definitive regression or improvement.
- Stop reopening half-stealing, driver sharing or worker ownership without new evidence.
- Stop adding experimental combinations to the supported public surface automatically.
- Stop duplicating runtime and HTTP performance investigations.
- Keep large raw archives on oats, with hashes, scripts, summaries and reproducibility metadata in Git.

#### 10. What I verified

Verified independently

- Both requested Git revisions and their hosted workflow results.
- HTTP's older runtime pin.
- Relevant runtime, cancellation, HTTP, TLS and benchmark code.
- Selected Linux result tables and independently recomputed medians.
- Scheduler trace analysis scripts and committed summaries.
- A/A study existence and coverage.
- Relevant ADRs and external scheduling references.

Not independently verified

- Raw perf archives on oats.
- The cause of kernel migration decisions.
- Runtime behaviour under a stalled TLS handshake or blocked response write.
- Every confidence interval across all 73 metrics.
- Fresh builds, tests or benchmarks.

No files were changed and no benchmarks were run.


### Instructions to send to turul-rt

> Continue autonomously. Keep current defaults and configurable candidates. No scheduler rewrite.
>
> 1. Prioritise wake placement. Spend 45 minutes analysing existing oats traces by previous CPU occupancy, sleep duration, idle CPU availability, wake source, migration and wake-to-run delay. Check trace loss and attribution assumptions. Establish whether migration is a cause or symptom before changing scheduling.
> 2. Amend ADR-001 admission proposals. Preserve infallible spawn, explicitly bound admitted work through reservations, and implement configurable DNS concurrency with an initial default of 64, including bounded waiting and permits held until resolution actually finishes.
> 3. Reconcile statistical methods and qualification metrics with turul-http. Check Tokio's stable busy-event setting for equal tuning. Keep the existing performance targets.
> 4. Preserve the iterative cancellation fix. Coordinate updated CI pins with turul-http.
>
> Commit and push verified development work. No final scheduler selection, parking or publishing.

### Instructions to send to turul-http

> Continue autonomously and coordinate measurement windows with turul-rt.
>
> 1. Reproduce failing-first and address stalled writes and silent TLS shutdown. Add configurable write-progress protection.
> 2. Amend ADR-005 to include optional independent handler concurrency, stream headroom and global plus per-authority outbound limits. Clarify frame and SSE limit enforcement.
> 3. Record held-stream due-to-receipt, creation-to-receipt and timer lateness separately. Account for outstanding events at measurement boundaries. Preserve equal completed work and response correctness checks.
> 4. Coordinate primary performance metrics and equivalent Tokio tuning with turul-rt. Update the runtime pin and verify the current pair.
>
> Leave scheduler experiments to turul-rt. Commit and push verified development work. No parking or publishing.

## Research behind the scheduler hypotheses, 2026-12-28

What other schedulers do about the same delays, and what it predicts here. Only the Tokio rows were checked against source for this entry; the papers are cited from memory of their published results, were not re-read, and none of their figures is relied on.

| Source | Mechanism | Bearing here |
| --- | --- | --- |
| Tokio 1.55, `scheduler/multi_thread` (source read) | A task woken by a running task goes to a slot no other worker takes; no notification while a worker handles events; no notification while another worker is searching | Measured for the slot ([`next-task`](../../benchmarks/runtime-contract/traces/next-task/README.md)); notification is ADR-009 D14 |
| ZygOS (Prekas and others, SOSP 2017) | Queues per core lengthen the tail unless idle cores take waiting work | Stealing exists; whether a waiting task is taken soon enough is ADR-009 D15 |
| Shinjuku (Kaffes and others, NSDI 2019) | Short requests behind long ones dominate the tail; preemption bounds it | Safe Rust cannot preempt a poll. The remedies open here are classification, separate workers and a cooperative budget (ADR-009 D15) |
| Shenango (Ousterhout and others, NSDI 2019) | Idle cores are brought in from how long work has queued, not from how much | A candidate order or wake rule by queue age, only if D15 shows queueing behind other tasks |

The hypotheses, what is counted or traced and what ends each are in [ADR-009](../adr/ADR-009-executor-scheduling-policy.md) D14 and D15.
