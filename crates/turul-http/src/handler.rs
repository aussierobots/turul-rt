use std::future::Future;

use http::{Request, Response};
use turul_rt::{BoxFuture, MaybeSend, MaybeSync};

use crate::{Body, RequestContext};

/// Serves requests. One handler runs on every host; the host supplies the request, the context and the transport.
pub trait Handler: MaybeSend + MaybeSync + 'static {
    fn handle(
        &self,
        request: Request<Body>,
        cx: RequestContext,
    ) -> BoxFuture<'static, Response<Body>>;
}

impl<F, Fut> Handler for F
where
    F: Fn(Request<Body>, RequestContext) -> Fut + MaybeSend + MaybeSync + 'static,
    Fut: Future<Output = Response<Body>> + MaybeSend + 'static,
{
    fn handle(
        &self,
        request: Request<Body>,
        cx: RequestContext,
    ) -> BoxFuture<'static, Response<Body>> {
        Box::pin(self(request, cx))
    }
}

impl<H: Handler + ?Sized> Handler for std::sync::Arc<H> {
    fn handle(
        &self,
        request: Request<Body>,
        cx: RequestContext,
    ) -> BoxFuture<'static, Response<Body>> {
        (**self).handle(request, cx)
    }
}
