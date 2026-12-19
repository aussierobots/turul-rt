//! Synchronisation primitives. Bounded mpsc is a newtype over `async-channel`. Other primitives are not implemented yet.

pub mod mpsc {
    //! Bounded multi-producer, single-consumer channel. FIFO per sender; `send` waits while the channel is full; the
    //! channel closes when every sender has dropped, and `recv` then returns `None` once the queue is empty.

    /// Creates a channel holding at most `capacity` messages. `capacity` must be at least 1.
    pub fn channel<T>(capacity: usize) -> (Sender<T>, Receiver<T>) {
        let (tx, rx) = async_channel::bounded(capacity);
        (Sender { inner: tx }, Receiver { inner: rx })
    }

    /// Sending half. Every clone feeds the same queue, and the channel closes when the last clone drops.
    pub struct Sender<T> {
        inner: async_channel::Sender<T>,
    }

    impl<T> Clone for Sender<T> {
        fn clone(&self) -> Self {
            Self {
                inner: self.inner.clone(),
            }
        }
    }

    impl<T> Sender<T> {
        /// Waits for capacity, then enqueues `value`. Fails, returning the value, once every receiver has dropped.
        pub async fn send(&self, value: T) -> Result<(), SendError<T>> {
            self.inner
                .send(value)
                .await
                .map_err(|error| SendError(error.0))
        }
    }

    /// Receiving half.
    pub struct Receiver<T> {
        inner: async_channel::Receiver<T>,
    }

    impl<T> Receiver<T> {
        /// Waits for the next message. Returns `None` once every sender has dropped and the queue is empty.
        pub async fn recv(&self) -> Option<T> {
            self.inner.recv().await.ok()
        }
    }

    /// The channel was closed before the value could be sent. Carries the value back.
    #[derive(Debug, PartialEq, Eq)]
    pub struct SendError<T>(pub T);

    impl<T> std::fmt::Display for SendError<T> {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("sending on a closed channel")
        }
    }

    impl<T: std::fmt::Debug> std::error::Error for SendError<T> {}
}
