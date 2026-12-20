use std::future::Future;
use std::io;

use turul_rt::testing::{TestOptions, TestRuntime};

struct Mine;

impl TestRuntime for Mine {
    fn new(_options: &TestOptions) -> io::Result<Self> {
        Ok(Self)
    }

    fn block_on<F: Future>(&self, _future: F) -> F::Output {
        unimplemented!()
    }
}

fn main() {}
