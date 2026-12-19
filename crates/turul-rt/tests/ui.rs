//! Compile tests for the traits a third party implements and for the arguments of `#[turul_rt::test]`: what must
//! compile, and what must be refused with a message that names the problem. Expected messages are in `ui/*.stderr`;
//! regenerate them with `TRYBUILD=overwrite cargo test -p turul-rt --test ui` after a compiler upgrade changes the
//! wording.
#![cfg(not(target_family = "wasm"))]

#[test]
fn compile_tests() {
    let cases = trybuild::TestCases::new();
    cases.pass("tests/ui/backend_valid.rs");
    cases.pass("tests/ui/test_runtime_valid.rs");
    cases.compile_fail("tests/ui/backend_not_send.rs");
    cases.compile_fail("tests/ui/backend_missing_method.rs");
    cases.compile_fail("tests/ui/test_runtime_missing_method.rs");
    cases.compile_fail("tests/ui/macro/*.rs");
}
