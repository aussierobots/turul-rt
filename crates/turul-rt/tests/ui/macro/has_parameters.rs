struct Runtime;

#[turul_rt::test(runtime = Runtime)]
async fn takes_a_parameter(_value: u8) {}

fn main() {}
