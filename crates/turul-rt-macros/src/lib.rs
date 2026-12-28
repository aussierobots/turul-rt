#![forbid(unsafe_code)]

//! `turul-rt-macros`: the `#[turul_rt::main]` and `#[turul_rt::test]` attributes, re-exported by `turul-rt`. They expand
//! to paths of that crate, at `::turul_rt` or wherever `crate = <path>` says it is.

use proc_macro::TokenStream;
use quote::quote;
use syn::meta::ParseNestedMeta;
use syn::parse::Parser;
use syn::{Error, ItemFn, LitBool, LitInt, LitStr, Path, ReturnType, parse_macro_input};

/// Runs an async test function on a runtime the test names.
///
/// ```ignore
/// #[turul_rt::test(runtime = turul_rt_tokio::Runtime, start_paused)]
/// async fn a_sleep_takes_no_real_time() {
///     let handle = turul_rt::RuntimeHandle::current();
///     handle.sleep_until(handle.now() + turul_rt::Duration::from_secs(3600)).await;
/// }
/// ```
///
/// Arguments:
///
/// - `runtime = <path>` (required): a type that implements `turul_rt::testing::TestRuntime`.
/// - `start_paused`: the runtime's monotonic clock starts stopped (`TestOptions::start_paused`).
/// - `worker_threads = <n>`: a multi-threaded runtime with `n` workers; without it the runtime runs on the test thread.
/// - `crate = <path>`: where `turul-rt` is, for a dependency renamed in `Cargo.toml`.
///
/// A paused clock moves only the monotonic clock: `wall_now` stays real. tokio's paused clock also jumps to the next
/// timer when every task is idle, so a test that awaits a timer without advancing the clock completes at once.
///
/// The function takes no parameters. It may return anything a `#[test]` function may.
#[proc_macro_attribute]
pub fn test(arguments: TokenStream, item: TokenStream) -> TokenStream {
    let function = parse_macro_input!(item as ItemFn);
    match expand(arguments, function) {
        Ok(tokens) => tokens.into(),
        Err(error) => error.to_compile_error().into(),
    }
}

fn expand(arguments: TokenStream, function: ItemFn) -> Result<proc_macro2::TokenStream, Error> {
    let mut runtime: Option<Path> = None;
    let mut start_paused = false;
    let mut worker_threads: Option<usize> = None;
    let mut facade: Option<Path> = None;
    syn::meta::parser(|argument| {
        if argument.path.is_ident("crate") {
            facade = Some(argument.value()?.parse()?);
        } else if argument.path.is_ident("runtime") {
            runtime = Some(argument.value()?.parse()?);
        } else if argument.path.is_ident("start_paused") {
            start_paused = true;
        } else if argument.path.is_ident("worker_threads") {
            once(&argument, worker_threads.is_some())?;
            worker_threads = Some(workers(&argument)?);
        } else {
            return Err(argument.error(
                "unknown argument; expected `runtime`, `start_paused`, `worker_threads` or `crate`",
            ));
        }
        Ok(())
    })
    .parse(arguments)?;

    let Some(runtime) = runtime else {
        return Err(Error::new_spanned(
            &function.sig.ident,
            "expected `runtime = <path to a type that implements turul_rt::testing::TestRuntime>`",
        ));
    };
    if function.sig.asyncness.is_none() {
        return Err(Error::new_spanned(
            function.sig.fn_token,
            "the test function must be `async`",
        ));
    }
    if !function.sig.inputs.is_empty() {
        return Err(Error::new_spanned(
            &function.sig.inputs,
            "the test function takes no parameters",
        ));
    }

    let ItemFn {
        attrs,
        vis,
        sig,
        block,
        ..
    } = function;
    let name = sig.ident;
    let output = match sig.output {
        ReturnType::Default => quote!(),
        ReturnType::Type(arrow, ty) => quote!(#arrow #ty),
    };
    let worker_threads = match worker_threads {
        Some(count) => quote!(::core::option::Option::Some(#count)),
        None => quote!(::core::option::Option::None),
    };

    let facade = facade_path(facade);
    Ok(quote! {
        #(#attrs)*
        #[::core::prelude::v1::test]
        #vis fn #name() #output {
            // The body is a function of its own, so that the names used here cannot hide the caller's.
            async fn __turul_test() #output #block
            let mut options = #facade::testing::TestOptions::default();
            options.start_paused = #start_paused;
            options.worker_threads = #worker_threads;
            let runtime = <#runtime as #facade::testing::TestRuntime>::new(&options)
                .expect("the test runtime could not be built");
            #facade::testing::TestRuntime::block_on(&runtime, __turul_test())
        }
    })
}

/// The facade, where `crate = <path>` says, else at its own name.
fn facade_path(given: Option<Path>) -> proc_macro2::TokenStream {
    match given {
        Some(path) => quote!(#path),
        None => quote!(::turul_rt),
    }
}

/// Runs an async `main` on a runtime built by `turul_rt::Runtime::builder`.
///
/// ```ignore
/// use turul_rt::prelude::*;
///
/// #[turul_rt::main(worker_threads = 8)]
/// async fn main() {
///     let listener = TcpListener::bind(([127, 0, 0, 1], 0).into()).await;
/// }
/// ```
///
/// Arguments, each optional; a setting that is left out is left to the builder:
///
/// - `backend = "<name>"`: the backend, whatever `TURUL_BACKEND` says.
/// - `scheduler = "<name>"`: one of that backend's schedulers.
/// - `driver = "<name>"`, `turn = "adaptive:<microseconds>"` (or `elapsed:`, or `tasks:<n>`) and
///   `admit_shared = <bool>`: the native backend's experimental settings, as the builder's methods of those names take
///   them.
/// - `profile = "mixed-compute"` (or `"balanced"`, `"io-responsive"`): the native backend's settings for what the application is for, which another backend refuses.
/// - `fresh_first = <n>`: the native backend's experimental bound on woken tasks ahead of yielded ones.
/// - `watch_period_us = <n>` and `summon = "never"` (or `"several"`, `"any"`): the native backend's experimental `mio-few` settings.
/// - `busy_events = <n>`, `busy_wake = <bool>` and `steal_half = <bool>`: the native backend's experimental bound on the
///   events of a busy look, the wake-up after a full one and the stealing of half a queue.
/// - `next_task_slot = "shared"` (or `"private"`) and `next_task_newest = <bool>`: the native backend's experimental slot
///   for the task a running task spawns or wakes, and whether the newest takes it.
/// - `max_dns_lookups = <n>` and `max_waiting_dns_lookups = <n>`: the native backend's limits on name lookups.
/// - `max_reserved_tasks = <n>`: the most places the runtime has reserved at once, on every backend.
/// - `max_blocking_threads = <n>`, `max_waiting_blocking_jobs = <n>`, `blocking_idle_timeout_ms = <n>` and
///   `blocking_shutdown_grace_ms = <n>`: the limits of `spawn_blocking`, on every backend with threads.
/// - `tokio_event_interval = <n>`, `tokio_global_queue_interval = <n>`, `tokio_busy_events = <n>`,
///   `tokio_eager_driver_handoff = <bool>` and `tokio_lifo_slot = <bool>`: the tokio backend's settings, the last two of
///   which need a build with `--cfg tokio_unstable`.
/// - `compute_workers = <n>`: the native backend's workers for `TaskClass::Cpu` tasks, beside the worker threads.
/// - `control_workers = <n>`: native worker threads for `TaskClass::Control` tasks, which run nothing else.
/// - `compute_lending = <n>`: how many idle worker threads may also run them, fewer than all.
/// - `worker_threads = <n>`: the workers of a multi-thread runtime.
/// - `current_thread`: tasks run on the main thread.
/// - `crate = <path>`: where `turul-rt` is, for a dependency renamed in `Cargo.toml`.
///
/// The function takes no parameters and may return anything `main` may. It panics if the runtime cannot be started.
/// Nothing is set for the whole process.
#[proc_macro_attribute]
pub fn main(arguments: TokenStream, item: TokenStream) -> TokenStream {
    let function = parse_macro_input!(item as ItemFn);
    let name = function.sig.ident.clone();
    match expand_main(arguments, function) {
        Ok(tokens) => tokens.into(),
        // The function stays, so that a missing `main` is not reported beside what is wrong.
        Err(error) => {
            let error = error.to_compile_error();
            quote!(#error fn #name() {}).into()
        }
    }
}

fn expand_main(
    arguments: TokenStream,
    function: ItemFn,
) -> Result<proc_macro2::TokenStream, Error> {
    let mut facade: Option<Path> = None;
    let mut backend: Option<LitStr> = None;
    let mut scheduler: Option<LitStr> = None;
    let mut driver: Option<LitStr> = None;
    let mut turn: Option<LitStr> = None;
    let mut admit_shared: Option<LitBool> = None;
    let mut watch_period: Option<syn::LitInt> = None;
    let mut summon: Option<LitStr> = None;
    let mut profile: Option<LitStr> = None;
    let mut fresh_first: Option<syn::LitInt> = None;
    let mut busy_events: Option<syn::LitInt> = None;
    let mut busy_wake: Option<syn::LitBool> = None;
    let mut steal_half: Option<syn::LitBool> = None;
    let mut next_task_slot: Option<LitStr> = None;
    let mut next_task_newest: Option<syn::LitBool> = None;
    let mut max_dns_lookups: Option<syn::LitInt> = None;
    let mut max_waiting_dns_lookups: Option<syn::LitInt> = None;
    let mut max_reserved_tasks: Option<syn::LitInt> = None;
    let mut max_blocking_threads: Option<syn::LitInt> = None;
    let mut max_waiting_blocking_jobs: Option<syn::LitInt> = None;
    let mut blocking_idle_timeout_ms: Option<syn::LitInt> = None;
    let mut blocking_shutdown_grace_ms: Option<syn::LitInt> = None;
    let mut worker_threads: Option<usize> = None;
    let mut current_thread = false;
    let mut compute_workers: Option<syn::LitInt> = None;
    let mut compute_lending: Option<syn::LitInt> = None;
    let mut control_workers: Option<syn::LitInt> = None;
    let mut tokio_event_interval: Option<syn::LitInt> = None;
    let mut tokio_global_queue_interval: Option<syn::LitInt> = None;
    let mut tokio_busy_events: Option<syn::LitInt> = None;
    let mut tokio_eager_driver_handoff: Option<syn::LitBool> = None;
    let mut tokio_lifo_slot: Option<syn::LitBool> = None;

    syn::meta::parser(|argument| {
        if argument.path.is_ident("crate") {
            once(&argument, facade.is_some())?;
            facade = Some(argument.value()?.parse()?);
        } else if argument.path.is_ident("backend") {
            once(&argument, backend.is_some())?;
            backend = Some(name(&argument)?);
        } else if argument.path.is_ident("scheduler") {
            once(&argument, scheduler.is_some())?;
            scheduler = Some(name(&argument)?);
        } else if argument.path.is_ident("driver") {
            once(&argument, driver.is_some())?;
            driver = Some(name(&argument)?);
        } else if argument.path.is_ident("turn") {
            once(&argument, turn.is_some())?;
            turn = Some(name(&argument)?);
        } else if argument.path.is_ident("admit_shared") {
            once(&argument, admit_shared.is_some())?;
            admit_shared = Some(argument.value()?.parse()?);
        } else if argument.path.is_ident("watch_period_us") {
            once(&argument, watch_period.is_some())?;
            watch_period = Some(argument.value()?.parse()?);
        } else if argument.path.is_ident("fresh_first") {
            once(&argument, fresh_first.is_some())?;
            fresh_first = Some(argument.value()?.parse()?);
        } else if argument.path.is_ident("profile") {
            once(&argument, profile.is_some())?;
            profile = Some(name(&argument)?);
        } else if argument.path.is_ident("summon") {
            once(&argument, summon.is_some())?;
            summon = Some(name(&argument)?);
        } else if argument.path.is_ident("busy_events") {
            once(&argument, busy_events.is_some())?;
            busy_events = Some(argument.value()?.parse()?);
        } else if argument.path.is_ident("busy_wake") {
            once(&argument, busy_wake.is_some())?;
            busy_wake = Some(argument.value()?.parse()?);
        } else if argument.path.is_ident("steal_half") {
            once(&argument, steal_half.is_some())?;
            steal_half = Some(argument.value()?.parse()?);
        } else if argument.path.is_ident("next_task_slot") {
            once(&argument, next_task_slot.is_some())?;
            next_task_slot = Some(name(&argument)?);
        } else if argument.path.is_ident("next_task_newest") {
            once(&argument, next_task_newest.is_some())?;
            next_task_newest = Some(argument.value()?.parse()?);
        } else if argument.path.is_ident("max_dns_lookups") {
            once(&argument, max_dns_lookups.is_some())?;
            max_dns_lookups = Some(argument.value()?.parse()?);
        } else if argument.path.is_ident("max_reserved_tasks") {
            once(&argument, max_reserved_tasks.is_some())?;
            max_reserved_tasks = Some(argument.value()?.parse()?);
        } else if argument.path.is_ident("max_blocking_threads") {
            once(&argument, max_blocking_threads.is_some())?;
            max_blocking_threads = Some(argument.value()?.parse()?);
        } else if argument.path.is_ident("max_waiting_blocking_jobs") {
            once(&argument, max_waiting_blocking_jobs.is_some())?;
            max_waiting_blocking_jobs = Some(argument.value()?.parse()?);
        } else if argument.path.is_ident("blocking_idle_timeout_ms") {
            once(&argument, blocking_idle_timeout_ms.is_some())?;
            blocking_idle_timeout_ms = Some(argument.value()?.parse()?);
        } else if argument.path.is_ident("blocking_shutdown_grace_ms") {
            once(&argument, blocking_shutdown_grace_ms.is_some())?;
            blocking_shutdown_grace_ms = Some(argument.value()?.parse()?);
        } else if argument.path.is_ident("max_waiting_dns_lookups") {
            once(&argument, max_waiting_dns_lookups.is_some())?;
            max_waiting_dns_lookups = Some(argument.value()?.parse()?);
        } else if argument.path.is_ident("tokio_event_interval") {
            once(&argument, tokio_event_interval.is_some())?;
            tokio_event_interval = Some(argument.value()?.parse()?);
        } else if argument.path.is_ident("tokio_global_queue_interval") {
            once(&argument, tokio_global_queue_interval.is_some())?;
            tokio_global_queue_interval = Some(argument.value()?.parse()?);
        } else if argument.path.is_ident("tokio_busy_events") {
            once(&argument, tokio_busy_events.is_some())?;
            tokio_busy_events = Some(argument.value()?.parse()?);
        } else if argument.path.is_ident("tokio_eager_driver_handoff") {
            once(&argument, tokio_eager_driver_handoff.is_some())?;
            tokio_eager_driver_handoff = Some(argument.value()?.parse()?);
        } else if argument.path.is_ident("tokio_lifo_slot") {
            once(&argument, tokio_lifo_slot.is_some())?;
            tokio_lifo_slot = Some(argument.value()?.parse()?);
        } else if argument.path.is_ident("compute_workers") {
            once(&argument, compute_workers.is_some())?;
            compute_workers = Some(argument.value()?.parse()?);
        } else if argument.path.is_ident("control_workers") {
            once(&argument, control_workers.is_some())?;
            control_workers = Some(argument.value()?.parse()?);
        } else if argument.path.is_ident("compute_lending") {
            once(&argument, compute_lending.is_some())?;
            compute_lending = Some(argument.value()?.parse()?);
        } else if argument.path.is_ident("worker_threads") {
            once(&argument, worker_threads.is_some())?;
            worker_threads = Some(workers(&argument)?);
        } else if argument.path.is_ident("current_thread") {
            once(&argument, current_thread)?;
            current_thread = true;
        } else {
            return Err(argument.error(
                "unknown argument; expected `backend`, `profile`, `scheduler`, `driver`, `turn`, `admit_shared`, `watch_period_us`, `summon`, `fresh_first`, `busy_events`, `busy_wake`, `steal_half`, `next_task_slot`, `next_task_newest`, `max_dns_lookups`, `max_waiting_dns_lookups`, `max_reserved_tasks`, `max_blocking_threads`, `max_waiting_blocking_jobs`, `blocking_idle_timeout_ms`, `blocking_shutdown_grace_ms`, `tokio_event_interval`, `tokio_global_queue_interval`, `tokio_busy_events`, `tokio_eager_driver_handoff`, `tokio_lifo_slot`, `compute_workers`, `compute_lending`, `control_workers`, `worker_threads`, `current_thread` or `crate`",
            ));
        }
        if current_thread && worker_threads.is_some() {
            return Err(argument.error("a current-thread runtime has no worker threads"));
        }
        Ok(())
    })
    .parse(arguments)?;

    if function.sig.asyncness.is_none() {
        return Err(Error::new_spanned(
            function.sig.fn_token,
            "`main` must be `async`",
        ));
    }
    if !function.sig.inputs.is_empty() {
        return Err(Error::new_spanned(
            &function.sig.inputs,
            "`main` takes no parameters",
        ));
    }

    let ItemFn {
        attrs,
        vis,
        sig,
        block,
        ..
    } = function;
    let name = sig.ident;
    let output = match sig.output {
        ReturnType::Default => quote!(),
        ReturnType::Type(arrow, ty) => quote!(#arrow #ty),
    };
    let facade = facade_path(facade);
    let backend = backend.map(|backend| quote!(.backend(#backend)));
    let scheduler = scheduler.map(|scheduler| quote!(.scheduler(#scheduler)));
    let driver = driver.map(|driver| quote!(.driver(#driver)));
    let turn = turn.map(|turn| quote!(.turn(#turn)));
    let admit_shared = admit_shared.map(|admit| quote!(.admit_shared(#admit)));
    let watch_period = watch_period
        .map(|period| quote!(.watch_period(::core::time::Duration::from_micros(#period))));
    let summon = summon.map(|summon| quote!(.summon(#summon)));
    let profile = profile.map(|profile| quote!(.profile(#profile)));
    let fresh_first = fresh_first.map(|waits| quote!(.fresh_first(#waits)));
    let busy_events = busy_events.map(|most| quote!(.busy_events(#most)));
    let busy_wake = busy_wake.map(|wake| quote!(.busy_wake(#wake)));
    let steal_half = steal_half.map(|half| quote!(.steal_half(#half)));
    let next_task_slot = next_task_slot.map(|slot| quote!(.next_task_slot(#slot)));
    let next_task_newest = next_task_newest.map(|newest| quote!(.next_task_newest(#newest)));
    let max_dns_lookups = max_dns_lookups.map(|most| quote!(.max_dns_lookups(#most)));
    let max_waiting_dns_lookups =
        max_waiting_dns_lookups.map(|most| quote!(.max_waiting_dns_lookups(#most)));
    let max_reserved_tasks = max_reserved_tasks.map(|most| quote!(.max_reserved_tasks(#most)));
    let max_blocking_threads =
        max_blocking_threads.map(|most| quote!(.max_blocking_threads(#most)));
    let max_waiting_blocking_jobs =
        max_waiting_blocking_jobs.map(|most| quote!(.max_waiting_blocking_jobs(#most)));
    let blocking_idle_timeout_ms = blocking_idle_timeout_ms
        .map(|millis| quote!(.blocking_idle_timeout(::core::time::Duration::from_millis(#millis))));
    let blocking_shutdown_grace_ms = blocking_shutdown_grace_ms.map(
        |millis| quote!(.blocking_shutdown_grace(::core::time::Duration::from_millis(#millis))),
    );
    let tokio_event_interval =
        tokio_event_interval.map(|value| quote!(.tokio_event_interval(#value)));
    let tokio_global_queue_interval =
        tokio_global_queue_interval.map(|value| quote!(.tokio_global_queue_interval(#value)));
    let tokio_busy_events = tokio_busy_events.map(|value| quote!(.tokio_busy_events(#value)));
    let tokio_eager_driver_handoff =
        tokio_eager_driver_handoff.map(|value| quote!(.tokio_eager_driver_handoff(#value)));
    let tokio_lifo_slot = tokio_lifo_slot.map(|value| quote!(.tokio_lifo_slot(#value)));
    let compute_workers = compute_workers.map(|workers| quote!(.compute_workers(#workers)));
    let compute_lending = compute_lending.map(|workers| quote!(.compute_lending(#workers)));
    let control_workers = control_workers.map(|workers| quote!(.control_workers(#workers)));
    let worker_threads = worker_threads.map(|workers| quote!(.worker_threads(#workers)));
    let current_thread = current_thread.then(|| quote!(.current_thread()));

    Ok(quote! {
        #(#attrs)*
        #vis fn #name() #output {
            async fn __turul_main() #output #block
            let runtime = #facade::Runtime::builder()
                #backend
                #profile
                #scheduler
                #driver
                #turn
                #admit_shared
                #watch_period
                #summon
                #fresh_first
                #busy_events
                #busy_wake
                #steal_half
                #next_task_slot
                #next_task_newest
                #max_dns_lookups
                #max_waiting_dns_lookups
                #max_reserved_tasks
                #max_blocking_threads
                #max_waiting_blocking_jobs
                #blocking_idle_timeout_ms
                #blocking_shutdown_grace_ms
                #tokio_event_interval
                #tokio_global_queue_interval
                #tokio_busy_events
                #tokio_eager_driver_handoff
                #tokio_lifo_slot
                #compute_workers
                #compute_lending
                #control_workers
                #worker_threads
                #current_thread
                .build()
                .expect("the runtime could not be started");
            #facade::__private::run(runtime, __turul_main())
        }
    })
}

/// Refuses an argument that was given before.
fn once(argument: &ParseNestedMeta<'_>, given: bool) -> Result<(), Error> {
    if given {
        return Err(argument.error("this argument is given twice"));
    }
    Ok(())
}

/// The number of worker threads an argument gives, which is at least one.
fn workers(argument: &ParseNestedMeta<'_>) -> Result<usize, Error> {
    let literal: LitInt = argument.value()?.parse()?;
    match literal.base10_parse()? {
        0 => Err(Error::new_spanned(
            literal,
            "a multi-thread runtime needs at least one worker thread",
        )),
        workers => Ok(workers),
    }
}

/// The name an argument gives, which is not empty.
fn name(argument: &ParseNestedMeta<'_>) -> Result<LitStr, Error> {
    let literal: LitStr = argument.value()?.parse()?;
    if literal.value().is_empty() {
        return Err(Error::new_spanned(literal, "a name is expected"));
    }
    Ok(literal)
}
