//! One process runs a tokio runtime and a native runtime together: each task sees its own runtime as current, handles
//! cross between them, a task of one joins a task of the other, and a channel carries values from one to the other.

use turul_rt::RuntimeHandle;
use turul_rt::sync::mpsc;
use turul_rt_native::Runtime as Native;
use turul_rt_tokio::Runtime as Tokio;

#[test]
fn each_task_sees_its_own_runtime_and_tasks_join_across_runtimes() {
    let tokio = Tokio::multi_thread(2).expect("the tokio runtime builds");
    let native = Native::multi_thread(2).expect("the native runtime builds");
    let (tokio_handle, native_handle) = (tokio.handle(), native.handle());
    assert_ne!(tokio_handle, native_handle);

    let seen = tokio.block_on({
        let (tokio_handle, native_handle) = (tokio_handle.clone(), native_handle.clone());
        async move {
            let here = RuntimeHandle::current() == tokio_handle;
            // A task of the native runtime, joined from a tokio task, sees the native runtime, and the tokio task is
            // current again afterwards.
            let there = native_handle
                .spawn({
                    let native_handle = native_handle.clone();
                    async move { RuntimeHandle::current() == native_handle }
                })
                .await
                .expect("the native task ends");
            (here, there, RuntimeHandle::current() == tokio_handle)
        }
    });
    assert_eq!(seen, (true, true, true));

    // The same from the native side.
    let seen = native.block_on({
        let (tokio_handle, native_handle) = (tokio_handle.clone(), native_handle.clone());
        async move {
            let here = RuntimeHandle::current() == native_handle;
            let there = tokio_handle
                .spawn({
                    let tokio_handle = tokio_handle.clone();
                    async move { RuntimeHandle::current() == tokio_handle }
                })
                .await
                .expect("the tokio task ends");
            (here, there, RuntimeHandle::current() == native_handle)
        }
    });
    assert_eq!(seen, (true, true, true));
}

#[test]
fn a_channel_carries_values_between_the_runtimes() {
    let tokio = Tokio::multi_thread(2).expect("the tokio runtime builds");
    let native = Native::multi_thread(2).expect("the native runtime builds");
    let (sender, receiver) = mpsc::channel::<u32>(8);
    let producer = native.handle().spawn(async move {
        for value in 0..100 {
            sender.send(value).await.expect("the receiver is open");
        }
    });
    let total = tokio.block_on(async move {
        let mut total = 0;
        while let Some(value) = receiver.recv().await {
            total += value;
        }
        total
    });
    native.block_on(producer).expect("the producer ends");
    assert_eq!(total, (0..100).sum());
}
