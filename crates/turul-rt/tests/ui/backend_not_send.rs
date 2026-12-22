use std::rc::Rc;

use turul_rt::{Backend, BoxFuture, ErasedTask, Instant, RuntimeHandle, SystemTime};

struct NotSend(Rc<u8>);

impl Backend for NotSend {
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
    let _ = RuntimeHandle::new(NotSend(Rc::new(0)));
}
