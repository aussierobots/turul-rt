//! Shutdown stops accepting, lets the request in flight finish, and ends a stream that watches the shutdown signal,
//! so it does not wait out its grace period.

use std::time::Duration;
#[cfg(feature = "native")]
use turul_http::NativeConnector as Connector;
#[cfg(not(feature = "native"))]
use turul_http::TokioConnector as Connector;
#[cfg(feature = "native")]
use turul_rt_native as backend;
#[cfg(not(feature = "native"))]
use turul_rt_tokio as backend;

use backend::Runtime;
use backend::net::TcpListener;
use turul_http::hyper::{Client, ClientConfig, Config, Server};
use turul_http::{Body, HttpClient, Request, RequestContext, Response, SendOptions};
use turul_rt::RuntimeHandle;
use turul_sse::{EventStream, StreamConfig};

async fn serve(request: Request<Body>, cx: RequestContext) -> Response<Body> {
    let runtime = RuntimeHandle::current();
    match request.uri().path() {
        "/slow" => {
            runtime
                .sleep_until(runtime.now() + Duration::from_millis(300))
                .await;
            Response::new(Body::from("finished"))
        }
        _ => {
            let (sender, body) = EventStream::channel(StreamConfig::default(), cx.shutdown());
            // The sender stays on the request scope, so the stream is open and idle until shutdown ends it.
            cx.spawn(async move { sender.closed().await });
            Response::new(body)
        }
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let runtime = Runtime::multi_thread(2)?;
    let handle = runtime.handle();
    runtime.block_on(async {
        let listener = TcpListener::bind(([127, 0, 0, 1], 0).into()).await?;
        let server = Server::bind(listener, serve, Config::default(), &handle)?;
        let client = std::sync::Arc::new(Client::new(Connector, &handle, ClientConfig::default()));
        let addr = server.local_addr();

        let slow = {
            let client = client.clone();
            handle.spawn(async move {
                let request = Request::builder()
                    .uri(format!("http://{addr}/slow"))
                    .body(Body::empty())?;
                let response = client.send(request, SendOptions::default()).await?;
                Ok::<_, Box<dyn std::error::Error + Send + Sync>>(
                    response.into_body().collect(64).await?,
                )
            })
        };
        let stream = {
            let client = client.clone();
            handle.spawn(async move {
                let request = Request::builder()
                    .uri(format!("http://{addr}/events"))
                    .body(Body::empty())?;
                let response = client.send(request, SendOptions::default()).await?;
                Ok::<_, Box<dyn std::error::Error + Send + Sync>>(
                    response.into_body().collect(1 << 20).await?,
                )
            })
        };
        handle
            .sleep_until(handle.now() + Duration::from_millis(100))
            .await;

        let began = handle.now();
        server.shutdown(Duration::from_secs(10)).await;
        println!(
            "shutdown took {:?} of a 10 s grace period",
            handle.now().duration_since(began)
        );
        assert!(handle.now().duration_since(began) < Duration::from_secs(5));

        let finished = slow.await?.map_err(|error| error.to_string())?;
        assert_eq!(&finished[..], b"finished");
        println!(
            "the request in flight finished: {}",
            String::from_utf8_lossy(&finished)
        );
        assert!(stream.await?.map_err(|error| error.to_string())?.is_empty());
        println!("the idle stream ended cleanly");
        Ok(())
    })
}
