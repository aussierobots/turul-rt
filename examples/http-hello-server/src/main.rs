//! Serves requests with a closure handler, then calls the server with the client and shuts it down.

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
use turul_http::{Body, HttpClient, Request, RequestContext, Response, SendOptions, StatusCode};

async fn hello(request: Request<Body>, cx: RequestContext) -> Response<Body> {
    match request.uri().path() {
        "/hello" => Response::new(Body::from(format!("hello from request {}", cx.request_id))),
        _ => {
            let mut missing = Response::new(Body::from("no such page"));
            *missing.status_mut() = StatusCode::NOT_FOUND;
            missing
        }
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let runtime = Runtime::multi_thread(2)?;
    let handle = runtime.handle();
    runtime.block_on(async {
        let listener = TcpListener::bind(([127, 0, 0, 1], 0).into()).await?;
        let server = Server::bind(listener, hello, Config::default(), &handle)?;
        let client = Client::new(Connector, &handle, ClientConfig::default());

        for path in ["/hello", "/elsewhere"] {
            let uri: turul_http::Uri = format!("http://{}{path}", server.local_addr()).parse()?;
            let request = Request::builder().uri(uri).body(Body::empty())?;
            let response = client.send(request, SendOptions::default()).await?;
            let status = response.status();
            let body = response.into_body().collect(1024).await?;
            println!("{path}: {status} {}", String::from_utf8_lossy(&body));
            assert_eq!(status == StatusCode::OK, path == "/hello");
        }
        server.shutdown(Duration::from_secs(1)).await;
        Ok(())
    })
}
