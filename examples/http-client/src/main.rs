//! The client pools connections: two requests to one server share one. A deadline and a cancellation token each end
//! a request the server never answers.

use std::future::pending;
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
use turul_http::{Body, HttpClient, HttpError, Request, RequestContext, Response, SendOptions};
use turul_rt::CancellationToken;

async fn serve(request: Request<Body>, cx: RequestContext) -> Response<Body> {
    if request.uri().path() == "/stuck" {
        return pending().await;
    }
    Response::new(Body::from(
        cx.remote_addr
            .map(|addr| addr.port())
            .unwrap_or(0)
            .to_string(),
    ))
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let runtime = Runtime::multi_thread(2)?;
    let handle = runtime.handle();
    runtime.block_on(async {
        let listener = TcpListener::bind(([127, 0, 0, 1], 0).into()).await?;
        let config = Config {
            request_timeout: None,
            ..Config::default()
        };
        let server = Server::bind(listener, serve, config, &handle)?;
        let client = Client::new(Connector, &handle, ClientConfig::default());
        let at = |path: &str| -> Result<turul_http::Uri, Box<dyn std::error::Error>> {
            Ok(format!("http://{}{path}", server.local_addr()).parse()?)
        };

        let mut ports = Vec::new();
        for _ in 0..2 {
            let request = Request::builder().uri(at("/port")?).body(Body::empty())?;
            let response = client.send(request, SendOptions::default()).await?;
            ports.push(response.into_body().collect(64).await?);
        }
        println!(
            "both requests came from client port {}",
            String::from_utf8_lossy(&ports[0])
        );
        assert_eq!(ports[0], ports[1], "the pooled connection was reused");
        assert_eq!(client.idle_connections(), 1);

        let late = SendOptions {
            deadline: Some(handle.now() + Duration::from_millis(100)),
            cancel: None,
        };
        let timed_out = client
            .send(
                Request::builder().uri(at("/stuck")?).body(Body::empty())?,
                late,
            )
            .await;
        assert!(matches!(timed_out, Err(HttpError::Timeout)));
        println!("a stuck request ended with: {}", timed_out.unwrap_err());

        let token = CancellationToken::new();
        let stopper = token.clone();
        let later = handle.clone();
        handle.spawn(async move {
            later
                .sleep_until(later.now() + Duration::from_millis(50))
                .await;
            stopper.cancel();
        });
        let options = SendOptions {
            deadline: None,
            cancel: Some(token),
        };
        let cancelled = client
            .send(
                Request::builder().uri(at("/stuck")?).body(Body::empty())?,
                options,
            )
            .await;
        assert!(matches!(cancelled, Err(HttpError::Cancelled)));
        println!("a stuck request ended with: {}", cancelled.unwrap_err());
        server.shutdown(Duration::from_secs(1)).await;
        Ok(())
    })
}
