//! Property test: over random sequences of create, clone, cancel and drop, the token reports what a plain model of
//! its semantics reports after every step, for `is_cancelled` and for whether waiting on it completes.

#[path = "common/token_ops.rs"]
mod token_ops;

use proptest::prelude::*;
use token_ops::{Model, Ours, replay, sequences};

proptest! {
    #[test]
    fn the_token_matches_the_model(ops in sequences()) {
        prop_assert_eq!(replay::<Ours>(&ops), replay::<Model>(&ops));
    }
}
