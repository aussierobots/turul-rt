use turul_rt::{Backend, ErasedTask, Instant, SystemTime};

struct Incomplete;

impl Backend for Incomplete {
    fn spawn(&self, task: ErasedTask) {
        drop(task);
    }

    fn now(&self) -> Instant {
        Instant::now()
    }

    fn wall_now(&self) -> SystemTime {
        SystemTime::now()
    }
}

fn main() {}
