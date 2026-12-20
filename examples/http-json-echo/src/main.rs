//! A JSON endpoint: it reads the body with a size limit, parses it, and answers with JSON. A body that is not JSON
//! gets a 400.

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
use serde_json::{Value, json};
use turul_http::hyper::{Client, ClientConfig, Config, Server};
use turul_http::{
    Body, HttpClient, Method, Request, RequestContext, Response, SendOptions, StatusCode,
};

async fn echo(request: Request<Body>, _cx: RequestContext) -> Response<Body> {
    let Ok(bytes) = request.into_body().collect(64 * 1024).await else {
        return status(
            StatusCode::PAYLOAD_TOO_LARGE,
            json!({"error": "body too large"}),
        );
    };
    match serde_json::from_slice::<Value>(&bytes) {
        Ok(value) => status(StatusCode::OK, json!({"echo": value, "bytes": bytes.len()})),
        Err(error) => status(StatusCode::BAD_REQUEST, json!({"error": error.to_string()})),
    }
}

fn status(code: StatusCode, value: Value) -> Response<Body> {
    let mut response = Response::new(Body::from(value.to_string()));
    *response.status_mut() = code;
    response.headers_mut().insert(
        "content-type",
        "application/json".parse().expect("a valid header"),
    );
    response
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let runtime = Runtime::multi_thread(2)?;
    let handle = runtime.handle();
    runtime.block_on(async {
        let listener = TcpListener::bind(([127, 0, 0, 1], 0).into()).await?;
        let server = Server::bind(listener, echo, Config::default(), &handle)?;
        let client = Client::new(Connector, &handle, ClientConfig::default());
        let uri: turul_http::Uri = format!("http://{}/", server.local_addr()).parse()?;

        for (body, expected) in [
            (r#"{"name":"turul","tags":[1,2]}"#, StatusCode::OK),
            ("not json", StatusCode::BAD_REQUEST),
        ] {
            let request = Request::builder()
                .method(Method::POST)
                .uri(uri.clone())
                .body(Body::from(body))?;
            let response = client.send(request, SendOptions::default()).await?;
            let status = response.status();
            let text = response.into_body().collect(4096).await?;
            println!("{status}: {}", String::from_utf8_lossy(&text));
            assert_eq!(status, expected);
        }
        server.shutdown(Duration::from_secs(1)).await;
        Ok(())
    })
}
