# M0a: inventory, dependency audit and public-API report

ADR-001 milestone M0, first half. Scope: pin the framework inputs, classify every tokio reference, reproduce the dependency audit, and report tokio types in public APIs. Baselines (benchmarks) are in [baseline-benchmarks.md](baseline-benchmarks.md). Harness and status: [`benchmarks/baseline/README.md`](../../benchmarks/baseline/README.md).

Nothing under `~/turul-a2a` or `~/turul-mcp-framework` was written. Builds ran in plain clones under `benchmarks/baseline/.inputs/` (git-ignored), each with its own target directory. ADR-001 and `adr-001-evidence.md` were not edited. Where this report disagrees with them, the difference is listed under "Differences from ADR-001 and the evidence doc".

## Pins and host

The HEAD of each framework repo is recorded as it is found. Both match the commits the evidence doc was checked against. The MCP repo does not track `Cargo.lock`, so a lock was captured once and every graph command runs with `--locked`.

<!-- BEGIN GENERATED: pins -->
| repo | source_head | head_date | evidence_commit | vs_evidence | lock |
|---|---|---|---|---|---|
| turul-a2a | 83e9a6d914e4b62daba9a118691c15c1e565ec8c | 2026-11-20 | 83e9a6d | same | tracked |
| turul-mcp-framework | dc8a74eb8df27faaf9426546758a46698dfa0555 | 2026-11-29 | dc8a74e | same | captured |
<!-- END GENERATED: pins -->

Host and toolchain, recorded with every result:

<!-- BEGIN GENERATED: env -->
| key | value |
|---|---|
| os | macOS 27.3 |
| kernel | Darwin 27.3.0 arm64 |
| hostname | fig.local |
| computer_name | fig |
| hw_model | Mac17,14 |
| cpu | Apple M5 Max |
| logical_cpus | 18 |
| performance_cores | 6 |
| memory_bytes | 68719476736 |
| rustc_stable | rustc 1.100.1 (20ddd0171 2026-11-25) |
| rustc_nightly | rustc 1.102.0-nightly (781473635 2026-12-17) |
| cargo_stable | cargo 1.100.1 (3acc79c0c 2026-11-05) |
<!-- END GENERATED: env -->

## Evidence-doc counts

The `#[tokio::test]` counts in `adr-001-evidence.md` were re-counted by `evidence_check.sh`.

<!-- BEGIN GENERATED: evidence-check -->
| repo | scope | counted | claimed | match |
|---|---|---|---|---|
| turul-a2a | all .rs | 983 | 983 | same |
| turul-a2a | crates/ | 944 | 944 | same |
| turul-mcp-framework | all .rs | 1541 | 1541 | same |
| turul-mcp-framework | crates/ | 983 | 983 | same |
<!-- END GENERATED: evidence-check -->

## Classified tokio inventory

`inventory.sh` classifies every Rust line that names tokio, by repo and crate, by class (production, test, example) and by kind (macro, spawn, time, sync, net-io, stream-util, runtime, other, and macro-emit for proc-macro crates). The full line-level table is `inventory-raw.tsv`. A self-check requires every tokio macro line that grep finds to be classified as a macro kind; it passes.

<!-- BEGIN GENERATED: inventory-summary -->
| repo | class | kind | lines |
|---|---|---|---|
| turul-a2a | example | macro | 66 |
| turul-a2a | example | net-io | 9 |
| turul-a2a | example | other | 8 |
| turul-a2a | example | spawn | 12 |
| turul-a2a | example | sync | 10 |
| turul-a2a | example | time | 26 |
| turul-a2a | prod | macro | 10 |
| turul-a2a | prod | net-io | 5 |
| turul-a2a | prod | other | 15 |
| turul-a2a | prod | runtime | 1 |
| turul-a2a | prod | spawn | 32 |
| turul-a2a | prod | stream-util | 4 |
| turul-a2a | prod | sync | 25 |
| turul-a2a | prod | time | 44 |
| turul-a2a | test | macro | 948 |
| turul-a2a | test | net-io | 29 |
| turul-a2a | test | other | 7 |
| turul-a2a | test | runtime | 1 |
| turul-a2a | test | spawn | 63 |
| turul-a2a | test | stream-util | 1 |
| turul-a2a | test | sync | 32 |
| turul-a2a | test | time | 126 |
| turul-mcp-framework | example | macro | 104 |
| turul-mcp-framework | example | net-io | 2 |
| turul-mcp-framework | example | other | 9 |
| turul-mcp-framework | example | spawn | 6 |
| turul-mcp-framework | example | sync | 7 |
| turul-mcp-framework | example | time | 44 |
| turul-mcp-framework | prod | macro | 12 |
| turul-mcp-framework | prod | macro-emit | 2 |
| turul-mcp-framework | prod | net-io | 11 |
| turul-mcp-framework | prod | other | 16 |
| turul-mcp-framework | prod | runtime | 3 |
| turul-mcp-framework | prod | spawn | 37 |
| turul-mcp-framework | prod | stream-util | 7 |
| turul-mcp-framework | prod | sync | 45 |
| turul-mcp-framework | prod | time | 67 |
| turul-mcp-framework | test | macro | 1536 |
| turul-mcp-framework | test | net-io | 6 |
| turul-mcp-framework | test | other | 6 |
| turul-mcp-framework | test | runtime | 2 |
| turul-mcp-framework | test | spawn | 122 |
| turul-mcp-framework | test | sync | 12 |
| turul-mcp-framework | test | time | 202 |
<!-- END GENERATED: inventory-summary -->

What the inventory shows:

- Most tokio references are in test code. Production references are a minority in both repos, and the mix of kinds differs: the production sets are dominated by time, sync and spawn.
- Each proc-macro reference is shown as macro-emit, so the ADR's "tokio paths in procedural-macro output" measure is covered by its own row.
- The classifier is line-level. Multi-line `use` groups count only on their first line, so the inventory is a lower bound for imports.

## Dependency audit, reproduced

`depgraph.sh` resolves each feature set with `cargo tree --locked` (no build). Packages, tokio features and tokio's direct dependents are recorded per set.

<!-- BEGIN GENERATED: depgraph-sets -->
| set | packages | tokio_features | tokio_direct_dependents | workspace_crates |
|---|---|---|---|---|
| turul-a2a-default | 198 | bytes,default,fs,full,io-std,io-util,libc,macros,mio,net,parking_lot,process,rt,rt-multi-thread,signal,signal-hook-registry,socket2,sync,time,tokio-macros | axum,hyper,hyper-rustls,hyper-util,reqwest,tokio-rustls,tokio-stream,tokio-util,tower,turul-a2a | 4 |
| turul-a2a-no-default | 198 | bytes,default,fs,full,io-std,io-util,libc,macros,mio,net,parking_lot,process,rt,rt-multi-thread,signal,signal-hook-registry,socket2,sync,time,tokio-macros | axum,hyper,hyper-rustls,hyper-util,reqwest,tokio-rustls,tokio-stream,tokio-util,tower,turul-a2a | 4 |
| turul-a2a-grpc | 216 | bytes,default,fs,full,io-std,io-util,libc,macros,mio,net,parking_lot,process,rt,rt-multi-thread,signal,signal-hook-registry,socket2,sync,time,tokio-macros | axum,h2,hyper,hyper-rustls,hyper-timeout,hyper-util,reqwest,tokio-rustls,tokio-stream,tokio-util,tonic,tower,turul-a2a | 4 |
| turul-a2a-aws-lambda | 242 | bytes,default,fs,full,io-std,io-util,libc,macros,mio,net,parking_lot,process,rt,rt-multi-thread,signal,signal-hook-registry,socket2,sync,time,tokio-macros | axum,hyper,hyper-rustls,hyper-util,lambda_runtime,reqwest,tokio-rustls,tokio-stream,tokio-util,tower,turul-a2a,turul-a2a-aws-lambda | 6 |
| turul-a2a-client | 156 | bytes,default,fs,io-util,libc,mio,net,rt,socket2,sync,time | hyper,hyper-rustls,hyper-util,reqwest,tokio-rustls,tokio-util,tower | 4 |
| mcp-stateless-2026 | 180 | bytes,default,fs,full,io-std,io-util,libc,macros,mio,net,parking_lot,process,rt,rt-multi-thread,signal,signal-hook-registry,socket2,sync,time,tokio-macros | h2,hyper,hyper-util,tokio-stream,tokio-util,turul-http-mcp-server,turul-mcp-server,turul-mcp-session-storage | 12 |
| mcp-default | 180 | bytes,default,fs,full,io-std,io-util,libc,macros,mio,net,parking_lot,process,rt,rt-multi-thread,signal,signal-hook-registry,socket2,sync,time,tokio-macros | h2,hyper,hyper-util,tokio-stream,tokio-util,turul-http-mcp-server,turul-mcp-server,turul-mcp-session-storage | 12 |
| mcp-lane-2025-11-25 | 137 | bytes,default,fs,full,io-std,io-util,libc,macros,mio,net,parking_lot,process,rt,rt-multi-thread,signal,signal-hook-registry,socket2,sync,time,tokio-macros | h2,hyper,hyper-util,tokio-stream,tokio-util,turul-http-mcp-server,turul-mcp-server,turul-mcp-session-storage,turul-mcp-task-storage | 11 |
| mcp-client | 194 | bytes,default,fs,full,io-std,io-util,libc,macros,mio,net,parking_lot,process,rt,rt-multi-thread,signal,signal-hook-registry,socket2,sync,time,tokio-macros | h2,hyper,hyper-util,reqwest,tokio-util,tower,turul-mcp-client | 5 |
| mcp-aws-lambda | 257 | bytes,default,fs,full,io-std,io-util,libc,macros,mio,net,parking_lot,process,rt,rt-multi-thread,signal,signal-hook-registry,socket2,sync,time,tokio-macros | h2,hyper,hyper-util,lambda_runtime,tokio-stream,tokio-util,turul-http-mcp-server,turul-mcp-aws-lambda,turul-mcp-server,turul-mcp-session-storage | 16 |
<!-- END GENERATED: depgraph-sets -->

Locked versions of the crates named in the ADR's dependency audit, per set:

<!-- BEGIN GENERATED: audit -->
| crate | turul-a2a-default | turul-a2a-no-default | turul-a2a-grpc | turul-a2a-aws-lambda | turul-a2a-client | mcp-stateless-2026 | mcp-default | mcp-lane-2025-11-25 | mcp-client | mcp-aws-lambda |
|---|---|---|---|---|---|---|---|---|---|---|
| hyper | v1.12.0 | v1.12.0 | v1.12.0 | v1.12.0 | v1.12.0 | v1.13.1 | v1.13.1 | v1.13.1 | v1.13.1 | v1.13.1 |
| hyper-util | v0.1.21 | v0.1.21 | v0.1.21 | v0.1.21 | v0.1.21 | v0.1.22 | v0.1.22 | v0.1.22 | v0.1.22 | v0.1.22 |
| axum | v0.8.9 | v0.8.9 | v0.8.9 | v0.8.9 | absent | absent | absent | absent | absent | absent |
| reqwest | v0.13.5 | v0.13.5 | v0.13.5 | v0.13.5 | v0.13.5 | absent | absent | absent | v0.13.5 | absent |
| lambda_runtime | absent | absent | absent | v1.5.0 | absent | absent | absent | absent | absent | v1.5.1 |
| lambda_http | absent | absent | absent | v1.3.2 | absent | absent | absent | absent | absent | v1.3.3 |
| aws-config | absent | absent | absent | absent | absent | absent | absent | absent | absent | absent |
| aws-smithy-runtime | absent | absent | absent | absent | absent | absent | absent | absent | absent | absent |
| aws-smithy-async | absent | absent | absent | absent | absent | absent | absent | absent | absent | absent |
| aws-smithy-runtime-api | absent | absent | absent | absent | absent | absent | absent | absent | absent | absent |
| aws-smithy-http-client | absent | absent | absent | absent | absent | absent | absent | absent | absent | absent |
| aws-sdk-dynamodb | absent | absent | absent | absent | absent | absent | absent | absent | absent | absent |
| aws-sdk-sqs | absent | absent | absent | absent | absent | absent | absent | absent | absent | absent |
| sqlx | absent | absent | absent | absent | absent | absent | absent | absent | absent | absent |
| tonic | absent | absent | v0.14.9 | absent | absent | absent | absent | absent | absent | absent |
| turul-jwt-validator | absent | absent | absent | absent | absent | absent | absent | absent | absent | absent |
| wiremock | absent | absent | absent | absent | absent | absent | absent | absent | absent | absent |
| tokio-util | v0.7.20 | v0.7.20 | v0.7.20 | v0.7.20 | v0.7.20 | v0.7.20 | v0.7.20 | v0.7.20 | v0.7.20 | v0.7.20 |
| tokio-stream | v0.1.19 | v0.1.19 | v0.1.19 | v0.1.19 | absent | v0.1.19 | v0.1.19 | v0.1.19 | absent | v0.1.19 |
<!-- END GENERATED: audit -->

Findings:

- **The stateless MCP build enables tokio's `full` feature.** Three framework crates depend on tokio directly, through `tokio.workspace = true`, and the workspace declares tokio with `features = ["full"]`: `turul-mcp-server`, `turul-http-mcp-server` and `turul-mcp-session-storage`. turul-a2a's `turul-a2a` crate has the same direct dependency (`tokio = { workspace = true }`), so its default set also enables `full`.
- **turul-a2a-client is not tokio-free either.** It enables `rt`, `net` and `time` through reqwest and hyper-util. Its features are narrower than the server sets, and they are not `sync` alone.
- **The stateless build is a subset of the 2025-11-25 lane.** The lane adds `turul-mcp-json-rpc-server`, `turul-mcp-protocol-2025-11-25` and `turul-mcp-task-storage`, consistent with `impact.md` ("task-storage is 2025-lane only").
- **turul-mcp-client's dev-dependencies pull a published `turul-mcp-server` 0.3.47** (`turul-mcp-server-legacy`, a frozen server for a legacy-probe test). It is not in any normal graph above, and it is not in the ADR. The dev graph is audited in the next section.

## Dev-dependency graph

`devgraph.sh` compares the normal graph with the normal-plus-dev graph for the same feature sets (`cargo tree`, resolution only, `--locked`, in the plain clones), and for each framework's whole workspace. The dev graph of a set covers the dev-dependencies of the selected workspace members only, which is how cargo resolves them. `tokio_features_added_by_dev` is what the dev graph enables beyond the normal graph. `tokio_dependents_added_by_dev` lists the crates that depend on tokio only through dev-dependencies.

<!-- BEGIN GENERATED: devgraph-sets -->
| set | normal_packages | dev_only_packages | tokio_features_added_by_dev | tokio_dependents_added_by_dev | published_server_0_3_in_dev_graph |
|---|---|---|---|---|---|
| turul-a2a-default | 147 | 81 | test-util | deadpool,h2,sqlx-core,sqlx-macros-core,turul-jwt-validator,wiremock | no |
| turul-a2a-no-default | 147 | 81 | test-util | deadpool,h2,sqlx-core,sqlx-macros-core,turul-jwt-validator,wiremock | no |
| turul-a2a-grpc | 159 | 76 | test-util | deadpool,sqlx-core,sqlx-macros-core,turul-jwt-validator,wiremock | no |
| turul-a2a-aws-lambda | 178 | 12 | test-util | deadpool,h2,wiremock | no |
| turul-a2a-client | 116 | 24 | full,io-std,macros,parking_lot,process,rt-multi-thread,signal,signal-hook-registry,test-util,tokio-macros | deadpool,h2,turul-a2a-client,wiremock | no |
| mcp-stateless-2026 | 143 | 98 | test-util | hyper-rustls,reqwest,tokio-rustls,tower,turul-jwt-validator,turul-mcp-oauth | no |
| mcp-default | 143 | 98 | test-util | hyper-rustls,reqwest,tokio-rustls,tower,turul-jwt-validator,turul-mcp-oauth | no |
| mcp-lane-2025-11-25 | 111 | 103 | test-util | hyper-rustls,reqwest,tokio-rustls,tower,turul-jwt-validator,turul-mcp-oauth | no |
| mcp-client | 151 | 140 | test-util | deadpool,hyper-rustls,tokio-rustls,tokio-stream,tokio-test,turul-http-mcp-server,turul-jwt-validator,turul-mcp-oauth,turul-mcp-server,turul-mcp-session-storage,turul-mcp-task-storage,wiremock | yes |
| mcp-aws-lambda | 196 | 17 | test-util | tokio-test | no |
| turul-a2a-workspace | 333 | 34 | test-util | deadpool,sqlx-core,sqlx-macros-core,turul-a2a-auth,turul-a2a-client,turul-a2a-patterns,wiremock | no |
| turul-mcp-workspace | 474 | 27 | none | deadpool,turul-ext-tasks-backend-e2e,turul-mcp-builders,turul-mcp-derive,turul-mcp-ext-tasks,turul-mcp-json-rpc-server,turul-mcp-protocol,turul-mcp-protocol-2025-06-18,turul-mcp-protocol-2025-11-25,turul-mcp-protocol-2026-07-28,wiremock | yes |
<!-- END GENERATED: devgraph-sets -->

Findings:

- **Every set adds tokio's `test-util`.** The A2A suite's 32 `start_paused` tests use it, and the paused clock in `turul-rt-tokio` needs it too. A dev-only check can allow `test-util` and nothing else.
- **Only turul-a2a-client's dev graph widens tokio further.** Its normal graph enables `rt`, `net` and `time`; its dev graph also enables `full`, `macros`, `rt-multi-thread` and `process`. Its own dev-dependency is `tokio = { workspace = true, features = ["test-util"] }`, and the workspace declaration of tokio enables `full`, so a dev job that fails on any tokio feature outside `test-util` fails this crate until that declaration narrows.
- **The published `turul-mcp-server` 0.3.47 appears in the MCP client's dev graph only** (and in the MCP workspace graph). It declares `tokio` and `tokio-util` with `features = ["full"]`, so it keeps `full` in that graph for as long as the legacy-probe test exists. It adds no tokio feature beyond what the normal graph already enables, because the frameworks' own declarations already enable `full`. Once the frameworks drop `full`, the legacy server is the one dev-only source of it, and the dev-dependency job needs an explicit allowance for it or the test needs to move out of the client.
- **Tokio dependents that exist only through dev-dependencies** are test and harness crates: `wiremock`, `deadpool`, `h2`, `sqlx-core` and `sqlx-macros-core` (A2A); `tokio-test`, `hyper-rustls`, `tokio-rustls`, `reqwest` and `tower` (MCP); and the frameworks' own crates. ADR-001 names only `wiremock` and tokio as the differential oracle as dev-only tokio users, so the dev-only allowlist is longer than the ADR's list.
- **The dev-dependency job ADR-001 describes does not exist yet.** With these figures, it can be written as: tokio features outside `sync` and `test-util` fail unless the enabling crate is on a named allowlist (wiremock, tokio-test, deadpool, sqlx, the legacy server). No framework change is needed for the audit itself.

## Public-API report

`public_api.sh` builds nightly rustdoc JSON for each library crate in both repos (default features, locked) and lists public items whose signatures name a tokio path. `cargo +nightly` is used only for rustdoc; `rust-toolchain.toml` is unchanged. `cargo-public-api` was not used, because the raw JSON is enough for this count.

<!-- BEGIN GENERATED: public-api-crates -->
| repo | crate | status | public_items | tokio_items |
|---|---|---|---|---|
| turul-a2a | turul-a2a-proto | ok | 266 | 0 |
| turul-a2a | turul-a2a-types | ok | 234 | 0 |
| turul-a2a | turul-a2a | ok | 519 | 4 |
| turul-a2a | turul-a2a-auth | ok | 21 | 0 |
| turul-a2a | turul-a2a-client | ok | 105 | 0 |
| turul-a2a | turul-a2a-aws-lambda | ok | 71 | 0 |
| turul-a2a | turul-a2a-patterns | ok | 70 | 0 |
| turul-a2a | streaming-agent | ok | 5 | 0 |
| turul-a2a | callback-agent | ok | 11 | 1 |
| turul-a2a | conversation-agent | ok | 5 | 0 |
| turul-a2a | interrupting-agent | ok | 2 | 0 |
| turul-mcp-framework | turul-mcp-json-rpc-server | ok | 30 | 0 |
| turul-mcp-framework | turul-mcp-protocol-2025-06-18 | ok | 1068 | 0 |
| turul-mcp-framework | turul-mcp-protocol-2025-11-25 | ok | 1294 | 0 |
| turul-mcp-framework | turul-mcp-protocol-2026-07-28 | ok | 1256 | 0 |
| turul-mcp-framework | turul-mcp-schema-validation | ok | 6 | 0 |
| turul-mcp-framework | turul-mcp-ext-apps | ok | 72 | 0 |
| turul-mcp-framework | turul-mcp-ext-server-card | ok | 61 | 0 |
| turul-mcp-framework | turul-mcp-ext-skills | ok | 122 | 0 |
| turul-mcp-framework | turul-mcp-ext-tasks | ok | 164 | 0 |
| turul-mcp-framework | turul-mcp-protocol | ok | 5 | 0 |
| turul-mcp-framework | turul-mcp-session-storage | ok | 70 | 0 |
| turul-mcp-framework | turul-mcp-task-storage | ok | 55 | 0 |
| turul-mcp-framework | turul-mcp-server-state-storage | ok | 29 | 0 |
| turul-mcp-framework | turul-http-mcp-server | ok | 362 | 11 |
| turul-mcp-framework | turul-mcp-server | ok | 407 | 7 |
| turul-mcp-framework | turul-mcp-builders | ok | 297 | 0 |
| turul-mcp-framework | turul-mcp-oauth | ok | 49 | 0 |
| turul-mcp-framework | turul-mcp-client | ok | 318 | 4 |
| turul-mcp-framework | turul-mcp-aws-lambda | ok | 129 | 0 |
| turul-mcp-framework | mcp-e2e-shared | ok | 61 | 0 |
| turul-mcp-framework | mcp-resources-tests | ok | 30 | 0 |
| turul-mcp-framework | mcp-prompts-tests | ok | 39 | 0 |
| turul-mcp-framework | mcp-sampling-tests | ok | 14 | 0 |
| turul-mcp-framework | mcp-roots-tests | ok | 14 | 0 |
| turul-mcp-framework | mcp-elicitation-tests | ok | 13 | 0 |
<!-- END GENERATED: public-api-crates -->

Items (one row per public item that names tokio):

<!-- BEGIN GENERATED: public-api-items -->
| repo | crate | item | item_kind | tokio_path |
|---|---|---|---|---|
| turul-a2a | turul-a2a | set_spawned | function | tokio::runtime::task::join::JoinHandle |
| turul-a2a | turul-a2a | take_spawned | function | tokio::runtime::task::join::JoinHandle |
| turul-a2a | turul-a2a | subscribe | function | tokio::sync::broadcast::Receiver |
| turul-a2a | turul-a2a | new | function | tokio::sync::oneshot::Sender |
| turul-a2a | callback-agent | spawn_webhook_receiver | function | tokio::net::tcp::listener::TcpListener |
| turul-mcp-framework | turul-http-mcp-server | get_receiver | function | tokio::sync::broadcast::Receiver |
| turul-mcp-framework | turul-http-mcp-server | receiver | struct_field | tokio::sync::broadcast::Receiver |
| turul-mcp-framework | turul-http-mcp-server | sender | struct_field | tokio::sync::broadcast::Sender |
| turul-mcp-framework | turul-http-mcp-server | ConnectionsMap | type_alias | tokio::sync::rwlock::RwLock |
| turul-mcp-framework | turul-http-mcp-server | into_stream | function | tokio::sync::broadcast::error::RecvError |
| turul-mcp-framework | turul-http-mcp-server | get_sender | function | tokio::sync::broadcast::Sender |
| turul-mcp-framework | turul-http-mcp-server | SessionMap | type_alias | tokio::sync::mutex::Mutex |
| turul-mcp-framework | turul-http-mcp-server | receiver | struct_field | tokio::sync::broadcast::Receiver |
| turul-mcp-framework | turul-http-mcp-server | register_streaming_connection | function | tokio::sync::mpsc::bounded::Sender |
| turul-mcp-framework | turul-http-mcp-server | new | function | tokio::sync::broadcast::error::RecvError |
| turul-mcp-framework | turul-http-mcp-server | SessionConnections | type_alias | tokio::sync::mpsc::bounded::Sender |
| turul-mcp-framework | turul-mcp-server | get_session_event_receiver | function | tokio::sync::broadcast::Receiver |
| turul-mcp-framework | turul-mcp-server | subscribe_events | function | tokio::sync::broadcast::Receiver |
| turul-mcp-framework | turul-mcp-server | start_cleanup_task | function | tokio::runtime::task::join::JoinHandle |
| turul-mcp-framework | turul-mcp-server | run_with_sse_access | function | tokio::runtime::task::join::JoinHandle |
| turul-mcp-framework | turul-mcp-server | subscribe_all_session_events | function | tokio::sync::broadcast::Receiver |
| turul-mcp-framework | turul-mcp-server | (impl) | use | tokio |
| turul-mcp-framework | turul-mcp-server | event_sender | struct_field | tokio::sync::broadcast::Sender |
| turul-mcp-framework | turul-mcp-client | stream_handler | function | tokio::sync::mutex::MutexGuard |
| turul-mcp-framework | turul-mcp-client | EventReceiver | type_alias | tokio::sync::mpsc::unbounded::UnboundedReceiver |
| turul-mcp-framework | turul-mcp-client | set_receiver | function | tokio::sync::mpsc::unbounded::UnboundedReceiver |
| turul-mcp-framework | turul-mcp-client | set_response_sender | function | tokio::sync::mpsc::unbounded::UnboundedSender |
<!-- END GENERATED: public-api-items -->

Findings:

- Tokio types reach the public API of `turul-http-mcp-server`, `turul-mcp-server` and `turul-mcp-client` in the MCP repo, and of `turul-a2a` in the A2A repo. These are the surfaces M1 has to move to `turul-rt` types ("tokio types out of public APIs").
- The `callback-agent` example is counted as a library crate by `cargo metadata` and has one item. It is an example, not a published API.

## Differences from ADR-001 and the evidence doc

1. **Framework tokio `full` declarations are migration items, not policy breaches.** In the stateless build, four framework crates (`turul-a2a`, `turul-mcp-server`, `turul-http-mcp-server`, `turul-mcp-session-storage`) depend on tokio directly, and the workspace declarations enable `full`. ADR-001's dependency policy describes the end state, which these do not yet meet. This is today's state, which M1 replaces. The rows are in `docs/plans/adr-001-impact.md` under "Migration items found by M0".
2. **Reference lock for the MCP graph.** turul-mcp-framework does not track `Cargo.lock`. The captured lock is the reference graph for every MCP figure in these reports: `benchmarks/baseline/locks/turul-mcp-framework.Cargo.lock`, sha256 `be5a9651acb0a8474bf9f4aea3f20c5fc25fe087f21aab42f19dd5a2dd03deff`. The lock figures in `impact.md` come from turul-a2a's lock; for shared crates the MCP lock resolves different versions (for example hyper: see the `audit` table). Any migration estimate must name which lock it uses. Recording the captured lock is the fix.
3. **The dev-dependency graph is not in the ADR's audit.** A published framework crate (`turul-mcp-server` 0.3.47) is a dev-dependency of the MCP client. ADR-001 puts dev-dependencies in a separate check, which does not exist yet. The graph is now audited (section "Dev-dependency graph"); the check itself is not written.
4. **turul-a2a-client** is listed in the ADR's "sync only" discussion (through reqwest), but its resolved graph enables `rt`, `net` and `time`. The ADR's "Replace" plan for reqwest on native covers this; it is not a count error.

No ADR-001 decision is changed by these findings. Items 1 and 2 are a migration item and a reference graph; item 3 is an open audit. ADR-001 is not edited.

## Open items

- Dev-dependency check: the graph is audited; the CI job that enforces it is not written.
- Linux hosts: not provided; the results above are from the host in the table only.
- Multi-line `use` groups: counted by first line only (inventory is a lower bound for imports).
- Public-API: one default feature set per crate; the 2025-11-25 lane is not built.
