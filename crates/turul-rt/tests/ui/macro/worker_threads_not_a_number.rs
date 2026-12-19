struct Runtime;

#[turul_rt::test(runtime = Runtime, worker_threads = "two")]
async fn gives_a_string() {}

fn main() {}
