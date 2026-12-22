//! Differential test: over the same random sequences of create, clone, cancel and drop, turul-rt-core's token and
//! tokio-util's report the same after every step, for `is_cancelled` and for whether waiting on it completes.

#[path = "../../turul-rt-core/tests/common/token_ops.rs"]
mod token_ops;

use proptest::prelude::*;
use token_ops::{Ours, Tokens, ready_now, replay, sequences};

/// tokio-util's token, the oracle.
struct TokioUtil;

impl Tokens for TokioUtil {
    type Token = tokio_util::sync::CancellationToken;

    fn root() -> Self::Token {
        tokio_util::sync::CancellationToken::new()
    }

    fn child(parent: &Self::Token) -> Self::Token {
        parent.child_token()
    }

    fn cancel(token: &Self::Token) {
        token.cancel();
    }

    fn is_cancelled(token: &Self::Token) -> bool {
        token.is_cancelled()
    }

    fn wait_is_ready(token: &Self::Token) -> bool {
        ready_now(token.cancelled())
    }
}

proptest! {
    #[test]
    fn the_token_matches_tokio_utils(ops in sequences()) {
        prop_assert_eq!(replay::<Ours>(&ops), replay::<TokioUtil>(&ops));
    }
}
