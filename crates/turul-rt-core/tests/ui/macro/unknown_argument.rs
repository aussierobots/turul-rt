struct Runtime;

#[turul_rt::test(runtime = Runtime, flavor = "multi_thread")]
async fn uses_a_tokio_argument() {}

fn main() {}
