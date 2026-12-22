use turul_rt::{Backend, BoxFuture, ErasedTask, Instant, RuntimeHandle, SystemTime};

struct Mine;

impl Backend for Mine {
    fn spawn(&self, task: ErasedTask) {
        drop(task);
    }

    fn sleep_until(&self, _deadline: Instant) -> BoxFuture<'static, ()> {
        Box::pin(async {})
    }

    fn now(&self) -> Instant {
        Instant::now()
    }

    fn wall_now(&self) -> SystemTime {
        SystemTime::now()
    }
}

fn main() {
    let _ = RuntimeHandle::new(Mine);
}
