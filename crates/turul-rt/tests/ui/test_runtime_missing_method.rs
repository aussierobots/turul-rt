use std::io;

use turul_rt::testing::{TestOptions, TestRuntime};

struct Incomplete;

impl TestRuntime for Incomplete {
    fn new(_options: &TestOptions) -> io::Result<Self> {
        Ok(Self)
    }
}

fn main() {}
