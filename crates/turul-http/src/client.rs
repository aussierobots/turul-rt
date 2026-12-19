use http::{Request, Response};
use turul_rt::{BoxFuture, CancellationToken, Instant, MaybeSend, MaybeSync};

use crate::{Body, HttpError};

/// What a caller bounds one request with.
#[derive(Clone, Default)]
pub struct SendOptions {
    /// Covers connecting and the response head. A deadline for the body belongs to whoever reads it.
    pub deadline: Option<Instant>,
    /// Cancelling it abandons the request.
    pub cancel: Option<CancellationToken>,
}

/// Sends requests. Both frameworks' clients call this, and each host supplies an implementation.
pub trait HttpClient: MaybeSend + MaybeSync + 'static {
    fn send(
        &self,
        request: Request<Body>,
        options: SendOptions,
    ) -> BoxFuture<'static, Result<Response<Body>, HttpError>>;
}
