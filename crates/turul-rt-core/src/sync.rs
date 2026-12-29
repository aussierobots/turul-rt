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

        /// Enqueues `value` if there is room now, and otherwise returns it at once. It does not wait behind senders
        /// that are waiting for room.
        pub fn try_send(&self, value: T) -> Result<(), TrySendError<T>> {
            self.inner.try_send(value).map_err(|error| match error {
                async_channel::TrySendError::Full(value) => TrySendError::Full(value),
                async_channel::TrySendError::Closed(value) => TrySendError::Closed(value),
            })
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

        /// Takes the next message if one is queued now, without waiting.
        pub fn try_recv(&self) -> Result<T, TryRecvError> {
            self.inner.try_recv().map_err(|error| match error {
                async_channel::TryRecvError::Empty => TryRecvError::Empty,
                async_channel::TryRecvError::Closed => TryRecvError::Closed,
            })
        }
    }

    /// The channel was closed before the value could be sent. Carries the value back.
    #[derive(Debug, PartialEq, Eq, thiserror::Error)]
    #[error("sending on a closed channel")]
    pub struct SendError<T>(pub T);

    /// Why [`Sender::try_send`] did not send. Both carry the value back.
    #[derive(Debug, PartialEq, Eq, thiserror::Error)]
    pub enum TrySendError<T> {
        /// The channel holds as many messages as it may.
        #[error("sending on a full channel")]
        Full(T),
        /// Every receiver has dropped.
        #[error("sending on a closed channel")]
        Closed(T),
    }

    /// Why [`Receiver::try_recv`] took nothing.
    #[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
    pub enum TryRecvError {
        /// Nothing is queued, and a sender remains.
        #[error("receiving on an empty channel")]
        Empty,
        /// Nothing is queued, and every sender has dropped.
        #[error("receiving on a closed channel")]
        Closed,
    }
}
