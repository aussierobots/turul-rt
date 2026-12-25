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
