use std::future::poll_fn;
use std::pin::Pin;

use futures_io::{AsyncRead, AsyncWrite};

use std::future::Future;
use std::io;

use super::{Builder, Duration, Runtime, RuntimeHandle, available, choose, net, sync};
use crate::net::{Connect, Listener, Net};

fn on(backend: &str) -> Runtime {
    Runtime::builder()
        .backend(backend)
        .worker_threads(2)
        .build()
        .expect("starts")
}

/// The rule for any set of backends, including ones that do not exist yet.
#[test]
fn a_backend_must_be_there_and_none_stands_in_for_another() {
    let chosen = |asked, available: &[&'static str]| choose(asked, available).ok();
    assert_eq!(chosen(None, &[]), None);
    assert_eq!(chosen(Some("native"), &[]), None);
    assert_eq!(chosen(Some("native"), &["tokio"]), None);
    assert_eq!(chosen(None, &["tokio", "native"]), Some("native"));
    assert_eq!(chosen(None, &["native", "tokio"]), Some("native"));
    assert_eq!(chosen(Some("tokio"), &["native", "tokio"]), Some("tokio"));
    assert_eq!(chosen(Some("third"), &["native", "third"]), Some("third"));
    // With no default in the build, nothing is taken in its place, alone or first.
    assert_eq!(chosen(None, &["tokio"]), None);
    assert_eq!(chosen(None, &["third", "tokio"]), None);
}

/// A failure says what was asked for, not merely that something failed.
#[test]
fn what_is_asked_for_and_absent_is_refused_by_name() {
    let builder = || Runtime::builder().current_thread();
    let refused = |builder: Builder| builder.build().err().expect("refused").to_string();
    assert!(refused(builder().backend("absent")).contains("\"absent\" is not in this build"));
    assert!(
        refused(builder().worker_threads(2).backend("native")).contains(
            if cfg!(feature = "native") {
                "no worker threads"
            } else {
                "not in this build"
            }
        )
    );
    // A scheduler belongs to its backend: the one that has schedulers refuses a name it does not know.
    if cfg!(feature = "native") {
        assert!(refused(builder().backend("native").scheduler("absent")).contains("absent"));
    }
}

/// The native backend's settings reach it, and are refused where they would be ignored or said twice.
#[cfg(feature = "native")]
#[test]
fn the_native_settings_are_taken_by_native_alone() {
    use crate::native::{Driver, Options, Scheduler, Turn};

    let options = Options::new()
        .scheduler(Scheduler::WorkerLocal)
        .driver(Driver::Reactor);
    let builder = || Runtime::builder().worker_threads(2).native(options);
    let runtime = builder()
        .backend("native")
        .build()
        .expect("native takes them");
    assert_eq!(runtime.block_on(async { 1 }), 1);

    let refused = |builder: Builder| builder.build().err().expect("refused").to_string();
    assert!(refused(builder().backend("native").scheduler("reference")).contains("named twice"),);

    // Each setting reaches the backend, which alone can refuse these.
    let native = |options| Runtime::builder().backend("native").native(options);
    let no_turn = Options::new()
        .scheduler(Scheduler::Reference)
        .turn(Turn::Tasks(200));
    assert!(refused(native(no_turn).worker_threads(2)).contains("no turn"));
    let no_workers = native(Options::new().driver(Driver::MioFew)).current_thread();
    assert!(refused(no_workers).contains("serves worker threads"));
    let nothing_shared = native(Options::new().admit_shared(true)).current_thread();
    assert!(refused(nothing_shared).contains("admission"));
}

/// The settings the builder takes by name are read as the environment's are, and refused where they do not apply.
#[cfg(feature = "native")]
#[test]
fn the_named_settings_are_checked_by_the_builder() {
    use crate::native::{Driver, Options};

    let native = || Runtime::builder().backend("native").worker_threads(2);
    let runtime = native()
        .driver("reactor")
        .turn("adaptive:250")
        .admit_shared(false)
        .build()
        .expect("native takes them");
    assert_eq!(runtime.block_on(async { 1 }), 1);

    let refused = |builder: Builder| builder.build().err().expect("refused").to_string();
    assert!(refused(native().driver("absent")).contains("absent"));
    assert!(refused(native().turn("adaptive")).contains("no turn"));
    assert!(refused(native().turn("tasks:0")).contains("no turn"));
    let again = native()
        .driver("reactor")
        .native(Options::new().driver(Driver::Reactor));
    assert!(refused(again).contains("set twice"));
    assert!(refused(native().current_thread().driver("mio-few")).contains("worker"));
}

#[cfg(feature = "native")]
#[test]
fn a_profile_is_refused_where_it_cannot_apply() {
    use crate::native::{Options, Profile};

    let refused = |builder: Builder| builder.build().err().expect("refused").to_string();
    let native = || Runtime::builder().backend("native").worker_threads(2);
    assert!(native().profile("mixed-compute").build().is_ok());
    assert!(native().profile("balanced").build().is_ok());
    assert!(refused(native().profile("mixed-compute-2")).contains("mixed-compute-2"));
    assert!(native().profile("io-responsive").build().is_ok());
    assert!(refused(native().profile("io-responsive-9")).contains("io-responsive-9"));
    let current = Runtime::builder().backend("native").current_thread();
    assert!(refused(current.profile("mixed-compute")).contains("worker"));
    let twice = native()
        .profile("mixed-compute")
        .native(Options::new().profile(Profile::MixedCompute));
    assert!(refused(twice).contains("set twice"));
    for backend in available() {
        if backend != "native" {
            let other = || Runtime::builder().backend(backend).worker_threads(2);
            assert!(refused(other().profile("mixed-compute")).contains("profile"));
            let options = Options::new().profile(Profile::MixedCompute);
            assert!(refused(other().native(options)).contains("profile"));
        }
    }
}

/// A profile named in code is refused on another backend whether or not native is in the build.
#[test]
fn a_profile_named_by_name_is_refused_on_another_backend() {
    for backend in available() {
        if backend != "native" {
            let builder = Runtime::builder().backend(backend).worker_threads(2);
            let refused = builder
                .profile("mixed-compute")
                .build()
                .err()
                .expect("refused");
            assert!(refused.to_string().contains("profile"), "{backend}");
        }
    }
}

/// What one backend alone takes is passed over by the others, so that a program tuned for it runs on them.
#[cfg(feature = "native")]
#[test]
fn another_backends_settings_are_ignored() {
    use crate::native::{Driver, Options};

    for backend in available() {
        if backend != "native" {
            let runtime = Runtime::builder()
                .backend(backend)
                .scheduler("worker-local")
                .driver("mio-few")
                .turn("tasks:64")
                .admit_shared(false)
                .watch_period(std::time::Duration::from_millis(2))
                .summon("any")
                .busy_events(0)
                .busy_wake(false)
                .steal_half(true)
                .next_task_slot("absent")
                .next_task_newest(true)
                .max_dns_lookups(0)
                .max_waiting_dns_lookups(0)
                .native(Options::new().driver(Driver::Reactor))
                .worker_threads(2)
                .build()
                .expect("ignored");
            assert_eq!(runtime.block_on(async { 1 }), 1);
        }
    }
}

/// Tokio's settings, given by name in code or to the attribute, reach tokio's backend, which refuses what it cannot
/// take.
#[cfg(feature = "tokio")]
#[test]
fn a_tokio_setting_reaches_tokio() {
    let tokio = || Runtime::builder().backend("tokio").worker_threads(2);
    for builder in [
        tokio().tokio_event_interval(0),
        tokio().tokio_global_queue_interval(0),
        tokio().tokio_busy_events(0),
    ] {
        assert!(builder.build().is_err());
    }
    // Another backend passes them over.
    #[cfg(feature = "native")]
    Runtime::builder()
        .backend("native")
        .worker_threads(2)
        .tokio_event_interval(0)
        .tokio_lifo_slot(false)
        .build()
        .expect("ignored");
    let set = tokio()
        .tokio_event_interval(7)
        .tokio_global_queue_interval(31)
        .tokio_busy_events(32)
        .tokio_lifo_slot(true)
        .tokio_eager_driver_handoff(false);
    set.build().expect("applies");
    // A current-thread runtime has no slot to take away, and a build without `tokio_unstable` cannot.
    let current = Runtime::builder().backend("tokio").current_thread();
    assert!(current.tokio_lifo_slot(false).build().is_err());

    #[turul_rt::main(backend = "tokio", tokio_event_interval = 0, worker_threads = 2)]
    async fn event_interval() {}
    #[turul_rt::main(backend = "tokio", tokio_global_queue_interval = 0, worker_threads = 2)]
    async fn global_queue_interval() {}
    #[turul_rt::main(backend = "tokio", tokio_busy_events = 0, worker_threads = 2)]
    async fn busy_events() {}
    #[turul_rt::main(backend = "tokio", tokio_eager_driver_handoff = true, current_thread)]
    async fn eager() {}
    #[turul_rt::main(backend = "tokio", tokio_lifo_slot = false, current_thread)]
    async fn lifo_slot() {}
    for main in [
        event_interval as fn(),
        global_queue_interval,
        busy_events,
        eager,
        lifo_slot,
    ] {
        assert!(std::panic::catch_unwind(main).is_err());
    }
}

/// The attribute passes the native settings to the builder.
#[test]
#[cfg_attr(not(feature = "native"), ignore = "names settings of native")]
fn the_attribute_sets_the_native_settings() {
    #[turul_rt::main(
        backend = "native",
        driver = "reactor",
        turn = "tasks:64",
        admit_shared = false,
        worker_threads = 2
    )]
    async fn set() -> u32 {
        7
    }
    #[turul_rt::main(backend = "native", turn = "soon")]
    async fn unread() {}
    assert_eq!(set(), 7);
    assert!(std::panic::catch_unwind(unread).is_err());
}

/// The settings for computing and `Control` workers, by the builder and by the attribute.
#[cfg(feature = "native")]
#[test]
fn the_pool_settings_reach_native_by_builder_and_attribute() {
    let runtime = Runtime::builder()
        .backend("native")
        .worker_threads(2)
        .compute_workers(2)
        .compute_lending(1)
        .control_workers(1)
        .build()
        .expect("builds");
    let settings = runtime.settings();
    for (name, value) in [
        ("compute_workers", "2"),
        ("compute_lending", "1"),
        ("control_workers", "1"),
    ] {
        assert!(settings.contains(&(name, value.to_owned())), "{name}");
    }

    #[turul_rt::main(
        backend = "native",
        worker_threads = 2,
        compute_workers = 1,
        compute_lending = 1,
        control_workers = 1
    )]
    async fn all() {}
    all();
    // Each is shown to arrive by a value the runtime refuses.
    #[turul_rt::main(backend = "native", worker_threads = 2, compute_workers = 0)]
    async fn no_compute() {}
    #[turul_rt::main(backend = "native", worker_threads = 2, compute_lending = 1)]
    async fn lends_to_nothing() {}
    #[turul_rt::main(backend = "native", worker_threads = 2, control_workers = 0)]
    async fn no_control() {}
    for main in [no_compute as fn(), lends_to_nothing, no_control] {
        assert!(std::panic::catch_unwind(main).is_err());
    }
}

/// A setting with no value the runtime refuses is shown to arrive by being set a second time in the native options.
#[cfg(feature = "native")]
#[test]
fn the_waiting_lookup_limit_reaches_the_native_options() {
    use crate::native::Options;

    #[turul_rt::main(backend = "native", max_waiting_dns_lookups = 0, worker_threads = 2)]
    async fn accepted() {}
    accepted();
    let twice = Runtime::builder()
        .backend("native")
        .worker_threads(2)
        .max_waiting_dns_lookups(1)
        .native(Options::new().max_waiting_dns_lookups(2))
        .build();
    let refused = twice.err().expect("refused").to_string();
    assert!(refused.contains("set twice"), "{refused}");
}

/// No backend starts a multi-thread runtime with no workers.
#[test]
fn a_runtime_with_no_workers_is_refused_by_every_backend() {
    for backend in available() {
        let refused = Runtime::builder()
            .backend(backend)
            .worker_threads(0)
            .build();
        let error = refused.err().expect("refused");
        assert_eq!(
            error.kind(),
            io::ErrorKind::InvalidInput,
            "{backend}: {error}"
        );
    }
}

/// Runtimes driven at the same time, on threads of their own, each keep to themselves and can still talk.
#[test]
#[allow(clippy::disallowed_methods)]
fn runtimes_run_concurrently_and_pass_values_between_them() {
    for backend in available() {
        let (send, receive) = sync::mpsc::channel::<u32>(1);
        let (left, right) = (on(backend), on(backend));
        let receiving = std::thread::spawn(move || {
            let expected = right.handle();
            right.block_on(async move {
                let mut total = 0;
                while let Some(value) = receive.recv().await {
                    assert!(RuntimeHandle::current() == expected);
                    total += value;
                }
                total
            })
        });
        left.block_on(async move {
            for value in 0..100 {
                send.send(value).await.expect("the other runtime receives");
            }
        });
        assert_eq!(receiving.join().expect("the other thread"), 4_950);
    }
}

/// The features decide what is listed, and nothing else.
#[test]
fn the_build_lists_the_backends_its_features_name() {
    let mut expected = Vec::new();
    if cfg!(feature = "native") {
        expected.push("native");
    }
    if cfg!(feature = "tokio") {
        expected.push("tokio");
    }
    assert_eq!(available(), expected);
    if expected.is_empty() {
        assert!(Runtime::builder().current_thread().build().is_err());
    }
}

/// Runtimes of every backend in the build run side by side, each on the backend asked for, and each task sees its own.
#[test]
fn runtimes_of_each_backend_run_in_one_process() {
    let runtimes: Vec<_> = available().into_iter().map(on).collect();
    let tasks: Vec<_> = runtimes
        .iter()
        .map(|runtime| {
            let expected = runtime.handle();
            runtime
                .handle()
                .spawn(async move { RuntimeHandle::current() == expected })
        })
        .collect();
    for ((runtime, name), task) in runtimes.iter().zip(available()).zip(tasks) {
        assert_eq!(runtime.backend(), name);
        assert!(runtime.block_on(task).expect("the task ran"));
    }
}

/// Connects through `connect` to `listener` and sends a byte each way, using only the traits.
async fn echo<L: Listener, C: Connect>(listener: L, connect: C) {
    let port = listener.local_addr().expect("bound").port();
    let runtime = listener.runtime().expect("belongs to a runtime");
    let served = runtime.spawn(async move {
        let (mut stream, _) = listener.accept().await.expect("accepts");
        let mut byte = [0; 1];
        poll_fn(|cx| Pin::new(&mut stream).poll_read(cx, &mut byte))
            .await
            .expect("reads");
        poll_fn(|cx| Pin::new(&mut stream).poll_write(cx, &byte))
            .await
            .expect("writes");
    });
    let mut client = connect.connect("127.0.0.1", port).await.expect("connects");
    poll_fn(|cx| Pin::new(&mut client).poll_write(cx, b"k"))
        .await
        .expect("writes");
    let mut back = [0; 1];
    poll_fn(|cx| Pin::new(&mut client).poll_read(cx, &mut back))
        .await
        .expect("reads");
    assert_eq!(&back, b"k");
    served.await.expect("the server task");
}

async fn listen(net: &Net) -> net::TcpListener {
    net.bind(([127, 0, 0, 1], 0).into()).await.expect("binds")
}

/// Sockets are made on the runtime their `Net` came from, from whichever runtime asks, and say so. Two runtimes of one
/// backend are told apart.
#[test]
fn sockets_stay_on_the_runtime_that_made_them() {
    for backend in available() {
        let owner = on(backend);
        let other = on(backend);
        let net = owner.net();
        assert!(Connect::runtime(&net) == Some(owner.handle()));
        assert!(Connect::runtime(&net) != Some(other.handle()));
        let listener = other.block_on(listen(&net));
        assert!(Listener::runtime(&listener) == Some(owner.handle()));
        let port = listener.local_addr().expect("bound").port();
        let mut client = other
            .block_on(net.connect("127.0.0.1", port))
            .expect("connects");
        let (mut accepted, _) = other.block_on(listener.accept()).expect("accepts");
        // The sockets are the owner's, so they go on working without the runtime that asked for them.
        drop(other);
        owner.block_on(async move {
            poll_fn(|cx| Pin::new(&mut client).poll_write(cx, b"k"))
                .await
                .expect("writes");
            let mut byte = [0; 1];
            poll_fn(|cx| Pin::new(&mut accepted).poll_read(cx, &mut byte))
                .await
                .expect("reads");
            assert_eq!(&byte, b"k");
        });
    }
}

/// Each backend's sockets, reached without naming it, carry bytes both ways, from a current-thread runtime too.
#[test]
fn a_current_thread_runtime_makes_and_serves_its_sockets() {
    for backend in available() {
        let runtime = Runtime::builder()
            .backend(backend)
            .current_thread()
            .build()
            .expect("starts");
        let net = runtime.net();
        runtime.block_on(async move { echo(listen(&net).await, net).await });
    }
}

/// Once the runtime that made them has shut down, accepting, reading, writing and making sockets fail, those already
/// waiting included, whichever runtime runs them.
#[test]
fn sockets_of_a_runtime_that_has_shut_down_report_errors() {
    for backend in available() {
        let (owner, other) = (on(backend), on(backend));
        let net = owner.net();
        let listener = std::sync::Arc::new(other.block_on(listen(&net)));
        let port = listener.local_addr().expect("bound").port();
        let mut client = other
            .block_on(net.connect("127.0.0.1", port))
            .expect("connects");
        let (mut accepted, _) = other.block_on(listener.accept()).expect("accepts");
        let reading = other.handle().spawn(async move {
            let mut byte = [0; 1];
            poll_fn(|cx| Pin::new(&mut accepted).poll_read(cx, &mut byte))
                .await
                .is_err()
        });
        // A write to a peer that does not read, which waits once the buffers are full.
        let (unread, mut full) = other.block_on(async {
            let client = net.connect("127.0.0.1", port).await.expect("connects");
            let (server, _) = listener.accept().await.expect("accepts");
            (server, client)
        });
        let writing = other.handle().spawn(async move {
            let block = [0; 65_536];
            loop {
                if poll_fn(|cx| Pin::new(&mut full).poll_write(cx, &block))
                    .await
                    .is_err()
                {
                    return true;
                }
            }
        });
        let accepting = other.handle().spawn({
            let listener = listener.clone();
            async move { listener.accept().await.is_err() }
        });
        let handle = other.handle();
        other.block_on(handle.sleep_until(handle.now() + Duration::from_millis(200)));
        assert!(
            !writing.is_finished(),
            "{backend}: the write is not waiting"
        );
        drop(owner);
        other.block_on(async {
            let waiting = async { (accepting.await, reading.await, writing.await) };
            let (accept, read, write) = handle
                .timeout(Duration::from_secs(10), waiting)
                .await
                .unwrap_or_else(|_| panic!("{backend}: an operation was left waiting"));
            assert!(accept.expect("the task"), "{backend}: the waiting accept");
            assert!(read.expect("the task"), "{backend}: the waiting read");
            assert!(write.expect("the task"), "{backend}: the waiting write");
            drop(unread);
            assert!(
                listener.accept().await.is_err(),
                "{backend}: a later accept"
            );
            let written = poll_fn(|cx| Pin::new(&mut client).poll_write(cx, b"k")).await;
            assert!(written.is_err(), "{backend}: a later write");
            assert!(
                net.bind(([127, 0, 0, 1], 0).into()).await.is_err(),
                "{backend}: bind"
            );
            assert!(
                net.connect("127.0.0.1", port).await.is_err(),
                "{backend}: connect"
            );
        });
    }
}

/// Connects `wanted` times to a listener that accepts nothing, and counts the connections the system completes: those
/// its queue has room for.
fn queued(backlog: Option<u32>, wanted: usize, backend: &str) -> usize {
    let runtime = on(backend);
    let net = runtime.net();
    let listener = runtime
        .block_on(async {
            let any = ([127, 0, 0, 1], 0).into();
            match backlog {
                Some(backlog) => net.listener().backlog(backlog).bind(any).await,
                None => net.bind(any).await,
            }
        })
        .expect("binds");
    let addr = listener.local_addr().expect("an address");
    let mut held = Vec::new();
    for _ in 0..wanted {
        match std::net::TcpStream::connect_timeout(&addr, Duration::from_millis(200)) {
            Ok(stream) => held.push(stream),
            Err(_) => break,
        }
    }
    held.len()
}

#[test]
fn a_listener_queues_no_more_connections_than_its_backlog_allows() {
    for backend in available() {
        let queued = queued(Some(1), 20, backend);
        assert!((1..20).contains(&queued), "{backend}: {queued} queued");
    }
}

/// The system caps a backlog. Linux's cap is above the default here, and others' may not be.
#[test]
fn a_listener_queues_a_burst_of_connections_by_default() {
    let burst = if cfg!(target_os = "linux") { 300 } else { 100 };
    for backend in available() {
        assert_eq!(queued(None, burst, backend), burst, "{backend}");
    }
}

/// Code holding no runtime takes its sockets from the one it runs on, in the first task and in a spawned one.
#[test]
fn sockets_are_made_on_the_current_runtime_and_nowhere_else() {
    let outside = std::pin::pin!(net::TcpListener::bind(([127, 0, 0, 1], 0).into()))
        .poll(&mut std::task::Context::from_waker(std::task::Waker::noop()));
    assert!(matches!(outside, std::task::Poll::Ready(Err(_))));
    for backend in available() {
        let runtime = on(backend);
        let expected = runtime.handle();
        let spawned = runtime.handle().spawn(async move {
            let listener = net::TcpListener::bind(([127, 0, 0, 1], 0).into())
                .await
                .expect("binds");
            assert!(Listener::runtime(&listener) == Some(expected));
            echo(listener, Net::current().expect("in a task")).await;
        });
        runtime.block_on(async {
            spawned.await.expect("the task");
            let listener = net::TcpListener::bind(([127, 0, 0, 1], 0).into())
                .await
                .expect("binds in block_on");
            assert!(Listener::runtime(&listener) == Some(runtime.handle()));
        });
    }
}

/// With no backend named, a runtime is native wherever native is in the build, whatever else is, and fails for that
/// stated reason where it is not.
#[test]
fn an_unnamed_runtime_is_native_or_nothing() {
    if std::env::var_os(crate::BACKEND).is_some() {
        return;
    }
    match Runtime::builder().current_thread().build() {
        Ok(runtime) => assert_eq!(runtime.backend(), "native"),
        Err(error) => {
            let said = error.to_string();
            let absent =
                !cfg!(feature = "native") && said.contains("\"native\" is not in this build");
            assert!(absent, "{said}");
        }
    }
}

/// The attribute passes on what it is told, and `main` may return a `Result`.
#[test]
#[cfg_attr(not(feature = "native"), ignore = "names a scheduler of native")]
fn the_attribute_names_a_backend_and_a_scheduler() {
    #[turul_rt::main(backend = "native", scheduler = "worker-local", worker_threads = 2)]
    async fn named() -> Result<&'static str, std::fmt::Error> {
        RuntimeHandle::current()
            .spawn(async {})
            .await
            .map_err(|_| std::fmt::Error)?;
        let net = crate::net::Net::current().map_err(|_| std::fmt::Error)?;
        Ok(if format!("{net:?}").contains("Native") {
            "native"
        } else {
            "another"
        })
    }
    assert_eq!(named(), Ok("native"));
}

/// The attribute names a profile as it names any other setting.
#[test]
#[cfg_attr(not(feature = "native"), ignore = "names a profile of native")]
fn the_attribute_names_a_profile() {
    #[turul_rt::main(backend = "native", profile = "mixed-compute", worker_threads = 2)]
    async fn profiled() -> Result<(), std::fmt::Error> {
        RuntimeHandle::current()
            .spawn(async {})
            .await
            .map_err(|_| std::fmt::Error)
    }
    assert_eq!(profiled(), Ok(()));
}

/// A profile the attribute names reaches the builder, so one that native does not have is refused.
#[test]
#[should_panic(expected = "absent")]
#[cfg_attr(not(feature = "native"), ignore = "names a profile of native")]
fn the_attribute_passes_on_the_profile() {
    #[turul_rt::main(backend = "native", profile = "absent", worker_threads = 2)]
    async fn profiled() {}
    profiled();
}

/// The variable that names a profile is native's alone: another backend does not read it, whatever it says.
#[test]
#[cfg_attr(miri, ignore = "Miri cannot start a process")]
fn the_profile_variable_is_not_read_by_another_backend() {
    const CHILD: &str = "TURUL_RT_TEST_OTHER_BACKEND";
    if let Ok(backend) = std::env::var(CHILD) {
        let built = Runtime::builder().backend(&backend).worker_threads(2);
        built.build().expect("builds");
        return;
    }
    let test = "tests::the_profile_variable_is_not_read_by_another_backend";
    for backend in available() {
        if backend != "native" {
            let child = std::process::Command::new(std::env::current_exe().expect("a test binary"))
                .args(["--exact", test])
                .env(CHILD, backend)
                .env("TURUL_RT_NATIVE_PROFILE", "nonsense")
                .output()
                .expect("runs itself");
            let said = String::from_utf8_lossy(&child.stdout);
            assert!(
                child.status.success() && said.contains("1 passed"),
                "{backend}: {said}"
            );
        }
    }
}

/// Every setting of native given by name reaches the backend, which refuses what it cannot take.
#[test]
#[cfg_attr(not(feature = "native"), ignore = "settings of native")]
fn a_setting_given_by_name_reaches_native() {
    let native = || Runtime::builder().backend("native").worker_threads(2);
    let zero = std::time::Duration::ZERO;
    let current = Runtime::builder().backend("native").current_thread();
    for (builder, said) in [
        (native().scheduler("absent"), "absent"),
        (native().driver("absent"), "absent"),
        (native().turn("absent"), "absent"),
        (native().summon("absent"), "absent"),
        (native().profile("absent"), "absent"),
        (native().watch_period(zero), "watcher period"),
        (native().fresh_first(0), "at least one other"),
        (native().next_task_slot("absent"), "absent"),
        (native().next_task_newest(true), "no next-task slot"),
        (current.admit_shared(true), "admission"),
    ] {
        let refused = builder.build().err().expect(said).to_string();
        assert!(refused.contains(said), "{said}: {refused}");
    }
}

/// Every argument of the attribute that names a setting of native is passed to the builder.
#[test]
#[cfg_attr(not(feature = "native"), ignore = "settings of native")]
fn the_attribute_passes_on_every_setting() {
    #[turul_rt::main(backend = "native", scheduler = "absent", worker_threads = 2)]
    async fn scheduler() {}
    #[turul_rt::main(backend = "native", driver = "absent", worker_threads = 2)]
    async fn driver() {}
    #[turul_rt::main(backend = "native", turn = "absent", worker_threads = 2)]
    async fn turn() {}
    #[turul_rt::main(backend = "native", summon = "absent", worker_threads = 2)]
    async fn summon() {}
    #[turul_rt::main(backend = "native", watch_period_us = 0, worker_threads = 2)]
    async fn watch_period() {}
    #[turul_rt::main(backend = "native", fresh_first = 0, worker_threads = 2)]
    async fn fresh_first() {}
    #[turul_rt::main(backend = "native", admit_shared = true, current_thread)]
    async fn admit_shared() {}
    #[turul_rt::main(backend = "native", busy_events = 0, worker_threads = 2)]
    async fn busy_events() {}
    #[turul_rt::main(backend = "native", busy_wake = false, worker_threads = 2)]
    async fn busy_wake() {}
    #[turul_rt::main(backend = "native", steal_half = true, current_thread)]
    async fn steal_half() {}
    #[turul_rt::main(backend = "native", next_task_slot = "absent", worker_threads = 2)]
    async fn next_task_slot() {}
    #[turul_rt::main(backend = "native", next_task_newest = true, worker_threads = 2)]
    async fn next_task_newest() {}
    #[turul_rt::main(backend = "native", max_dns_lookups = 0, worker_threads = 2)]
    async fn dns_lookups() {}
    for (main, said) in [
        (scheduler as fn(), "absent"),
        (driver, "absent"),
        (turn, "absent"),
        (summon, "absent"),
        (watch_period, "watcher period"),
        (fresh_first, "at least one other"),
        (admit_shared, "admission"),
        (busy_events, "serve no socket"),
        (busy_wake, "bounded look"),
        (steal_half, "stealing half"),
        (next_task_slot, "absent"),
        (next_task_newest, "no next-task slot"),
        (dns_lookups, "no name would ever be resolved"),
    ] {
        let panic = std::panic::catch_unwind(main).expect_err(said);
        let refused = panic.downcast_ref::<String>().expect("a message").as_str();
        assert!(refused.contains(said), "{said}: {refused}");
    }
}

/// The attribute builds its runtime with the same builder and sets nothing process-wide.
#[test]
#[cfg_attr(
    not(feature = "native"),
    ignore = "names no backend, so needs the default"
)]
fn the_attribute_runs_the_body_on_the_runtime_it_describes() {
    #[turul_rt::main(current_thread)]
    async fn plain() -> u32 {
        RuntimeHandle::current()
            .spawn(async { 7 })
            .await
            .expect("the task ran")
    }
    #[turul_rt::main(worker_threads = 2)]
    async fn with_sockets() -> u16 {
        let listener = net::TcpListener::bind(([127, 0, 0, 1], 0).into()).await;
        listener.expect("binds").local_addr().expect("bound").port()
    }
    assert_eq!(plain(), 7);
    assert_ne!(with_sockets(), 0);
    assert!(RuntimeHandle::try_current().is_none());
}

/// A dependency renamed in a manifest is named to the attribute.
#[test]
#[cfg_attr(
    not(feature = "native"),
    ignore = "names no backend, so needs the default"
)]
fn the_attribute_follows_the_path_it_is_given() {
    use crate as renamed;

    #[renamed::main(crate = renamed, current_thread)]
    async fn body() -> bool {
        renamed::RuntimeHandle::try_current().is_some()
    }
    assert!(body());
}

/// How many places the runtime gives before it refuses one, up to ten.
fn places(runtime: &Runtime) -> usize {
    let held: Vec<_> = std::iter::from_fn(|| runtime.handle().try_reserve().ok())
        .take(10)
        .collect();
    held.len()
}

#[test]
fn the_reserved_task_limit_applies_on_every_backend() {
    for backend in available() {
        let builder = || Runtime::builder().backend(backend).worker_threads(2);
        let limited = builder().max_reserved_tasks(3).build().expect("builds");
        assert_eq!(places(&limited), 3, "{backend}");
        // A task of the runtime counts against the same places.
        let in_a_task = limited.block_on(async {
            let _held = RuntimeHandle::current().try_reserve().expect("free");
            let task = RuntimeHandle::current().spawn(async {
                std::iter::from_fn(|| RuntimeHandle::current().try_reserve().ok())
                    .map(std::mem::forget)
                    .take(10)
                    .count()
            });
            task.await.expect("completes")
        });
        assert_eq!(in_a_task, 2, "{backend}");

        let refused = builder().max_reserved_tasks(0).build();
        let error = refused.err().expect("refused");
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput, "{backend}");
    }
}

#[test]
#[cfg_attr(
    not(feature = "native"),
    ignore = "names no backend, so needs the default"
)]
fn the_attribute_sets_the_reserved_task_limit() {
    #[turul_rt::main(max_reserved_tasks = 1, current_thread)]
    async fn one() -> bool {
        let handle = RuntimeHandle::current();
        let _held = handle.try_reserve().expect("the only place");
        handle.try_reserve().is_err()
    }
    assert!(one());
}

/// The variable sets the limit where code does not, for every backend, and a value it cannot take fails the build.
#[test]
#[cfg_attr(miri, ignore = "Miri cannot start a process")]
fn the_reserved_task_limit_is_read_from_its_variable() {
    const CHILD: &str = "TURUL_RT_TEST_RESERVED";
    if let Ok(expected) = std::env::var(CHILD) {
        for backend in available() {
            let builder = || Runtime::builder().backend(backend).worker_threads(2);
            match expected.as_str() {
                "refused" => {
                    let error = builder().build().err().expect("refused");
                    assert!(
                        error.to_string().contains(crate::MAX_RESERVED_TASKS),
                        "{error}"
                    );
                }
                limit => {
                    let built = builder().build().expect("builds");
                    assert_eq!(places(&built), limit.parse::<usize>().unwrap(), "{backend}");
                }
            }
            let coded = builder()
                .max_reserved_tasks(5)
                .build()
                .expect("code decides");
            assert_eq!(places(&coded), 5, "{backend}");
        }
        return;
    }
    let test = "tests::the_reserved_task_limit_is_read_from_its_variable";
    for (value, expected) in [("2", "2"), ("many", "refused"), ("0", "refused")] {
        let child = std::process::Command::new(std::env::current_exe().expect("a test binary"))
            .args(["--exact", test])
            .env(CHILD, expected)
            .env(crate::MAX_RESERVED_TASKS, value)
            .output()
            .expect("runs itself");
        let said = String::from_utf8_lossy(&child.stdout);
        assert!(
            child.status.success() && said.contains("1 passed"),
            "{value}: {said}"
        );
    }
}

/// Jobs that are accepted and held until the sender is dropped, taken until one is refused: the places there are.
fn hold_blocking(
    handle: &RuntimeHandle,
) -> (Vec<std::sync::mpsc::Sender<()>>, Vec<crate::JoinHandle<()>>) {
    let mut held = (Vec::new(), Vec::new());
    while held.0.len() < 16 {
        let (release, released) = std::sync::mpsc::channel::<()>();
        let Ok(job) = handle.spawn_blocking(move || {
            let _ = released.recv();
        }) else {
            break;
        };
        held.0.push(release);
        held.1.push(job);
    }
    held
}

fn blocking_places(runtime: &Runtime) -> usize {
    hold_blocking(&runtime.handle()).0.len()
}

#[test]
#[cfg_attr(miri, ignore = "Miri runs no runtime with threads here")]
fn the_blocking_limits_apply_on_every_backend() {
    for backend in available() {
        let builder = || Runtime::builder().backend(backend).worker_threads(2);
        let runtime = builder()
            .max_blocking_threads(2)
            .max_waiting_blocking_jobs(1)
            .build()
            .expect("builds");
        assert_eq!(blocking_places(&runtime), 3, "{backend}");

        let none = builder().max_blocking_threads(0).build();
        let error = none.err().expect("refused");
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput, "{backend}");
    }
}

#[test]
#[cfg_attr(miri, ignore = "Miri runs no runtime with threads here")]
fn an_idle_blocking_thread_is_given_up_after_its_time() {
    for backend in available() {
        let runtime = Runtime::builder()
            .backend(backend)
            .worker_threads(2)
            .blocking_idle_timeout(Duration::from_millis(20))
            .build()
            .expect("builds");
        let thread = || {
            let job = runtime
                .handle()
                .spawn_blocking(|| std::thread::current().id())
                .expect("accepted");
            runtime.block_on(job).expect("completes")
        };
        let first = thread();
        std::thread::sleep(Duration::from_millis(500));
        assert_ne!(thread(), first, "{backend}");
    }
}

/// Runs `end` on another thread and fails if it has not returned within ten seconds.
#[allow(clippy::disallowed_methods)]
fn returns(backend: &str, end: impl FnOnce() + Send + 'static) {
    let (done, finished) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        end();
        let _ = done.send(());
    });
    finished
        .recv_timeout(Duration::from_secs(10))
        .unwrap_or_else(|_| panic!("{backend}: shutting down did not end"));
}

#[test]
#[cfg_attr(miri, ignore = "Miri runs no runtime with threads here")]
fn a_waiting_job_that_is_cancelled_never_runs_and_frees_its_place_on_every_backend() {
    for backend in available() {
        let runtime = Runtime::builder()
            .backend(backend)
            .worker_threads(2)
            .max_blocking_threads(1)
            .max_waiting_blocking_jobs(1)
            .build()
            .expect("builds");
        let handle = runtime.handle();
        // One place, taken by a job that holds the only thread until the end.
        let (release, released) = std::sync::mpsc::channel::<()>();
        let running = handle
            .spawn_blocking(move || released.recv().is_err())
            .expect("accepted");
        for way in ["abort", "scope cancel", "scope drop"] {
            let scope = handle.scope();
            let waiting = scope
                .spawn_blocking(move || panic!("a cancelled job ran"))
                .expect("the waiting place is free");
            assert!(handle.spawn_blocking(|| ()).is_err(), "{backend}, {way}");
            match way {
                "abort" => waiting.abort(),
                "scope cancel" => scope.cancel(),
                _ => drop(scope),
            }
            let ended: Result<(), _> = runtime.block_on(waiting);
            assert!(
                matches!(ended, Err(crate::JoinError::Cancelled)),
                "{backend}, {way}"
            );
        }
        drop(release);
        assert!(runtime.block_on(running).expect("completes"), "{backend}");
    }
}

#[test]
#[cfg_attr(miri, ignore = "Miri runs no runtime with threads here")]
fn shutting_down_waits_no_longer_than_the_grace_for_a_job_that_is_stuck() {
    for backend in available() {
        for explicit in [false, true] {
            let runtime = Runtime::builder()
                .backend(backend)
                .worker_threads(2)
                .max_blocking_threads(1)
                .max_waiting_blocking_jobs(1)
                .blocking_shutdown_grace(Duration::from_millis(if explicit {
                    600_000
                } else {
                    100
                }))
                .build()
                .expect("builds");
            let handle = runtime.handle();
            // Held to the end of the test: the running job never returns before then.
            let (held, mut jobs) = hold_blocking(&handle);
            let waiting = jobs.pop().expect("one waits");
            std::thread::sleep(Duration::from_millis(50));
            returns(backend, move || {
                if explicit {
                    runtime.shutdown_timeout(Duration::from_millis(100));
                } else {
                    drop(runtime);
                }
            });
            let after = Runtime::builder()
                .backend(backend)
                .worker_threads(1)
                .build()
                .expect("builds");
            assert!(
                matches!(after.block_on(waiting), Err(crate::JoinError::Cancelled)),
                "{backend}"
            );
            let late = handle.spawn_blocking(|| ()).expect("accepted");
            assert!(
                matches!(after.block_on(late), Err(crate::JoinError::Cancelled)),
                "{backend}"
            );
            drop(held);
        }
    }
}

#[test]
#[cfg_attr(miri, ignore = "Miri runs no runtime with threads here")]
fn a_runtime_dropped_inside_one_of_its_own_blocking_jobs_does_not_wait_for_itself() {
    for backend in available() {
        let runtime = Runtime::builder()
            .backend(backend)
            .worker_threads(2)
            .blocking_shutdown_grace(Duration::from_secs(600))
            .build()
            .expect("builds");
        let handle = runtime.handle();
        returns(backend, move || {
            let (done, finished) = std::sync::mpsc::channel();
            drop(
                handle
                    .spawn_blocking(move || {
                        drop(runtime);
                        done.send(()).expect("awaited");
                    })
                    .expect("accepted"),
            );
            finished.recv().expect("the job drops the runtime");
        });
    }
}

#[test]
#[cfg_attr(miri, ignore = "Miri has no sockets")]
fn a_name_is_resolved_while_every_blocking_job_thread_is_held() {
    for backend in available() {
        let runtime = Runtime::builder()
            .backend(backend)
            .worker_threads(2)
            .max_blocking_threads(1)
            .max_waiting_blocking_jobs(1)
            .build()
            .expect("builds");
        let held = hold_blocking(&runtime.handle());
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("binds");
        let port = listener.local_addr().expect("an address").port();
        let net = runtime.net();
        let connected = runtime.block_on(async {
            RuntimeHandle::current()
                .timeout(Duration::from_secs(10), net.connect("localhost", port))
                .await
        });
        connected
            .unwrap_or_else(|_| panic!("{backend}: the lookup waited for the jobs"))
            .expect("connects");
        drop(held);
    }
}

/// The variables set the limits where code does not, for every backend, and a value they cannot take fails the build.
#[test]
#[cfg_attr(miri, ignore = "Miri cannot start a process")]
fn the_blocking_limits_are_read_from_their_variables() {
    const CHILD: &str = "TURUL_RT_TEST_BLOCKING";
    if let Ok(expected) = std::env::var(CHILD) {
        for backend in available() {
            let builder = || Runtime::builder().backend(backend).worker_threads(2);
            match expected.as_str() {
                "refused" => {
                    let error = builder().build().err().expect("refused");
                    assert_eq!(error.kind(), io::ErrorKind::InvalidInput, "{backend}");
                }
                places => {
                    let built = builder().build().expect("builds");
                    assert_eq!(
                        blocking_places(&built),
                        places.parse::<usize>().unwrap(),
                        "{backend}"
                    );
                    // The stuck jobs above were released; the grace is the variable's.
                    returns(backend, move || drop(built));
                }
            }
            if expected != "refused" {
                let coded = builder()
                    .max_blocking_threads(3)
                    .max_waiting_blocking_jobs(2)
                    .build()
                    .expect("code decides");
                assert_eq!(blocking_places(&coded), 5, "{backend}");
            }
        }
        return;
    }
    let test = "tests::the_blocking_limits_are_read_from_their_variables";
    for (threads, expected) in [("1", "3"), ("many", "refused"), ("0", "refused")] {
        let child = std::process::Command::new(std::env::current_exe().expect("a test binary"))
            .args(["--exact", test])
            .env(CHILD, expected)
            .env(crate::MAX_BLOCKING_THREADS, threads)
            .env(crate::MAX_WAITING_BLOCKING_JOBS, "2")
            .env(crate::BLOCKING_IDLE_TIMEOUT_MS, "20")
            .env(crate::BLOCKING_SHUTDOWN_GRACE_MS, "100")
            .output()
            .expect("runs itself");
        assert!(
            child.status.success(),
            "{threads}: {}",
            String::from_utf8_lossy(&child.stdout)
        );
    }
}

#[test]
#[cfg_attr(
    not(feature = "native"),
    ignore = "names no backend, so needs the default"
)]
#[cfg_attr(miri, ignore = "Miri runs no runtime with threads here")]
fn the_attribute_sets_the_blocking_limits() {
    #[turul_rt::main(
        max_blocking_threads = 1,
        max_waiting_blocking_jobs = 0,
        blocking_idle_timeout_ms = 20,
        blocking_shutdown_grace_ms = 100,
        current_thread
    )]
    async fn places() -> usize {
        hold_blocking(&RuntimeHandle::current()).0.len()
    }
    assert_eq!(places(), 1);
}

/// A connection and its accepted end, on a listener and a connector made by `net`.
#[cfg(target_os = "linux")]
async fn pair(net: &Net) -> (net::TcpStream, net::TcpStream) {
    let listener = listen(net).await;
    let port = listener.local_addr().expect("bound").port();
    let client = net.connect("127.0.0.1", port).await.expect("connects");
    let (server, _) = listener.accept().await.expect("accepts");
    (client, server)
}

#[cfg(target_os = "linux")]
#[test]
fn connections_carry_the_tcp_options_of_their_net() {
    use crate::net::{TcpKeepalive, TcpOptions};

    let seconds = Duration::from_secs;
    for backend in available() {
        let runtime = Runtime::builder().backend(backend).build().expect("builds");
        let net = runtime.net();
        runtime.block_on(async move {
            let (client, server) = pair(&net).await;
            for (stream, user_timeout) in [(&client, Some(seconds(30))), (&server, None)] {
                let applied = stream.tcp_options().expect("reads");
                assert!(applied.keepalive);
                assert_eq!(applied.idle, Some(seconds(15)));
                assert_eq!(applied.interval, Some(seconds(15)));
                assert_eq!(applied.retries, Some(3));
                assert_eq!(applied.user_timeout, user_timeout);
            }
            let changed = net.clone().with_tcp(TcpOptions {
                keepalive: Some(TcpKeepalive {
                    idle: Duration::from_millis(1500),
                    interval: seconds(3),
                    retries: 5,
                }),
                connect_user_timeout: None,
                accept_user_timeout: Some(seconds(7)),
            });
            let (client, server) = pair(&changed).await;
            let (client, server) = (
                client.tcp_options().expect("reads"),
                server.tcp_options().expect("reads"),
            );
            assert_eq!(client.idle, Some(seconds(2)));
            assert_eq!(client.retries, Some(5));
            assert_eq!(client.user_timeout, None);
            assert_eq!(server.interval, Some(seconds(3)));
            assert_eq!(server.user_timeout, Some(seconds(7)));
            let off = net.with_tcp(TcpOptions {
                keepalive: None,
                connect_user_timeout: None,
                accept_user_timeout: None,
            });
            let (client, server) = pair(&off).await;
            for stream in [client, server] {
                let applied = stream.tcp_options().expect("reads");
                assert!(!applied.keepalive);
                assert_eq!(applied.user_timeout, None);
            }
        });
    }
}

/// A peer that stops reading ends a connection with a user timeout, and not one without.
#[cfg(target_os = "linux")]
#[test]
fn a_user_timeout_ends_a_connection_whose_peer_stops_reading() {
    use std::future::poll_fn;
    use std::pin::Pin;

    use futures_io::AsyncWrite;

    use crate::net::TcpOptions;

    /// Writes to a peer that reads nothing until an error, or for `limit`.
    async fn fails_within(
        mut stream: net::TcpStream,
        runtime: &RuntimeHandle,
        limit: Duration,
    ) -> bool {
        let block = vec![0_u8; 65_536];
        let writing = async move {
            loop {
                let wrote = poll_fn(|cx| Pin::new(&mut stream).poll_write(cx, &block)).await;
                if wrote.is_err() {
                    break;
                }
            }
        };
        runtime.timeout(limit, writing).await.is_ok()
    }

    for backend in available() {
        let runtime = Runtime::builder().backend(backend).build().expect("builds");
        let handle = runtime.handle();
        let net = runtime.net().with_tcp(TcpOptions {
            connect_user_timeout: Some(Duration::from_secs(1)),
            ..TcpOptions::default()
        });
        runtime.block_on(async move {
            let limit = Duration::from_secs(20);
            let (client, _unread) = pair(&net).await;
            assert!(fails_within(client, &handle, limit).await, "{backend}");
            let (_unread, server) = pair(&net).await;
            assert!(
                !fails_within(server, &handle, Duration::from_secs(4)).await,
                "{backend}"
            );
        });
    }
}

/// A live connection that says nothing outlasts the time it would take to give up on a peer that had gone: its probes
/// are answered.
#[cfg(target_os = "linux")]
#[test]
fn a_silent_connection_with_a_live_peer_is_kept() {
    use std::future::poll_fn;
    use std::pin::Pin;

    use futures_io::{AsyncRead, AsyncWrite};

    use crate::net::{TcpKeepalive, TcpOptions};

    let second = Duration::from_secs(1);
    for backend in available() {
        let runtime = Runtime::builder().backend(backend).build().expect("builds");
        let handle = runtime.handle();
        let net = runtime.net().with_tcp(TcpOptions {
            keepalive: Some(TcpKeepalive {
                idle: second,
                interval: second,
                retries: 2,
            }),
            connect_user_timeout: Some(second * 2),
            accept_user_timeout: Some(second * 2),
        });
        runtime.block_on(async move {
            let (mut client, mut server) = pair(&net).await;
            handle.sleep_until(handle.now() + second * 6).await;
            let wrote = poll_fn(|cx| Pin::new(&mut client).poll_write(cx, b"x")).await;
            assert_eq!(wrote.expect("writes"), 1, "{backend}");
            let mut read = [0_u8; 1];
            let got = poll_fn(|cx| Pin::new(&mut server).poll_read(cx, &mut read)).await;
            assert_eq!(got.expect("reads"), 1, "{backend}");
        });
    }
}
