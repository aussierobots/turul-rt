# Crates and publication: review and recommendations

22 December 2026. Nothing has been restructured or published; every crate is `publish = false`. The decisions at the end are the maintainer's.

## What is in the workspace

Source lines, without tests.

| Crate | Lines | Published? | Why it is a crate |
| --- | --- | --- | --- |
| `turul-rt-core` | 2,057 | yes | the contract backends and libraries depend on (ADR-013) |
| `turul-rt` | 956 | yes | the application facade over the backends, which depend on core (ADR-013) |
| `turul-rt-macros` | 271 | yes | procedural macros must be their own crate |
| `turul-rt-native` | 892 | yes | a backend; its dependencies must be absent from builds that do not choose it |
| `turul-rt-tokio` | 275 | yes | a backend, and the only way Tokio enters a build |
| `turul-rt-executor` | 2,166 | yes | core's public API names its type, and native depends on core |
| `turul-rt-fixtures` | 71 | never | checks that the public traits can be implemented on every target |
| six examples, the contract harness | | never | examples and measurement |
| `turul-rt-wasm`, `turul-task`, `turul-aws`, `turul-lambda-runtime` | 5 each | | **nothing: placeholders** |

## The executor and the contract

`RuntimeHandle::spawn` allocates once because it hands the future, by its own type, to the executor that allocates the task. A method that takes any future type cannot be called through `dyn Backend`, so core has to know a concrete executor:

- `Backend::executor` returns `Lent`, which holds a `turul_rt_executor::Executor`;
- `Backend::reference_executor` returns an `async_executor::Executor`, and `JoinHandle` holds `async-task` types.

So the executor cannot become a module of native today: core would have to depend on native, which depends on core. The second hook also ties core's semver to `async-executor`'s.

The way out is for core to allocate the task itself with `async-task` and give each runnable to the backend through an object-safe scheduling hook, which would also have to register tasks so that shutdown can drop them. It keeps one allocation but adds a virtual call to every schedule, unmeasured, and cannot serve `async-executor`, which registers tasks itself. **Recommendation:** keep `turul-rt-executor` as a published support crate with no stability of its own, and revisit when ADR-009 D10 picks a default scheduler, which is also when the reference hook can go. Until then, call the `executor` and `reference-executor` features unstable and for backend authors.

## Packaging: what fails today

Tried with `cargo package`, offline, on a copy of the tree, then each unpacked crate's tests built with only the other packages beside it.

| # | Fault | Effect | Fix |
| --- | --- | --- | --- |
| 1 | `turul-rt-core` and `turul-rt-native` list themselves as development dependencies with a version | core cannot be packaged at all | give those entries a path and no version |
| 2 | the backends' development dependency on the facade has a version | a publishing cycle: the facade depends on them | declare the facade in the workspace without a version; no published crate depends on it normally |
| 3 | the tokio and native tests include files from `../../turul-rt-core/tests/` | their packaged tests do not compile | move the shared socket and destruction suites into core's `conformance` module |
| 4 | core's tests relied on the features its own development dependency turned on | packaged tests do not compile without `--features` | `required-features` on those tests |
| 5 | the facade's compile-fail expectations name workspace paths | that test fails from the package | leave `tests/ui` out of the package |
| 6 | no package holds a licence file | the licence texts are not distributed | link `LICENSE-MIT` and `LICENSE-APACHE` into each published crate |
| 7 | crate READMEs link to `../../docs` | broken links on crates.io | link to the repository's URLs |

With 1 and 2 applied to the copy, all six packaged and built. Macros and executor tests build as they are. Crate names on crates.io have not been checked: that sends the names to an outside service, so it waits for a yes.

## Publication

- **Order:** `turul-rt-macros` and `turul-rt-executor`, then `turul-rt-core`, then `turul-rt-tokio` and `turul-rt-native`, then `turul-rt`. `cargo publish --workspace` computes it.
- **Versions:** the six share the workspace version and release together until 1.0. Requirements between them become exact (`=x.y.z`) from 0.1, so that a mixed set cannot resolve; at 0.0.x Cargo already treats them so.
- **Release:** a tag builds the release: the gates on that commit, a check that the tag, the workspace version and the changelog agree, then `cargo publish --workspace` through crates.io trusted publishing, so that no token is stored. The first release of each crate needs a token by hand, since trusted publishing is set up on a crate that exists. This is new infrastructure and is not built.
- **Guard:** a gate that lists the crates allowed to be publishable, so an example or harness cannot become so by omission.
- **`turul-http`** publishes after these: its path dependencies become version requirements, and the two `ci/*.rev` pins give way to them, with a CI job that builds both `main` branches together.

## Done since

The maintainer approved decisions 1 to 3 and deferred 4. The placeholders are removed and faults 1 to 7 are fixed; `scripts/check-package.sh` is the gate. Differences from the fixes above: the shared test sources are linked into each backend rather than moved, so core's test files stay the one definition; the tests of the facade's `test` attribute in the two backends are left out of their packages; and the gate packages a copy of the tree with `publish = false` removed, because Cargo will not resolve the crates against each other while they carry it.

## Decisions for the maintainer

1. Remove the four placeholder crates from the workspace until each has its first implementation. ADR-001 keeps them as planned. Recommended: yes.
2. Keep `turul-rt-executor` as a published support crate until the default scheduler is chosen. Recommended: yes.
3. Apply the packaging fixes 1 to 7, with a gate that packages and tests the publishable set. Recommended: yes, before any more features.
4. The release workflow above, when publication is near. Recommended: not yet.
