//! The pooled client and the server's own limits, over loopback on the tokio backend.

use std::sync::Arc;
use std::time::Duration;

use turul_http::hyper::{Client, ClientConfig, Config, Server};
use turul_http::{
    Body, HttpClient, HttpError, Request, RequestContext, Response, SendOptions, TokioConnector,
    Uri,
};
use turul_rt::RuntimeHandle;
use turul_rt_tokio::Runtime;
use turul_rt_tokio::net::TcpListener;

fn run<F: std::future::Future>(check: impl FnOnce(RuntimeHandle) -> F) -> F::Output {
    let runtime = Runtime::multi_thread(2).expect("runtime builds");
    let handle = runtime.handle();
    runtime.block_on(async move {
        handle
            .clone()
            .timeout(Duration::from_secs(30), check(handle))
            .await
            .expect("finished within its limit")
    })
}

async fn hello(_: Request<Body>, _: RequestContext) -> Response<Body> {
    Response::new(Body::from("hi"))
}

async fn start(handle: &RuntimeHandle, config: Config) -> Server {
    let listener = TcpListener::bind(([127, 0, 0, 1], 0).into()).await.unwrap();
    Server::bind(listener, hello, config, handle).unwrap()
}

fn get(server: &Server) -> Request<Body> {
    let uri: Uri = format!("http://{}/", server.local_addr()).parse().unwrap();
    Request::builder().uri(uri).body(Body::empty()).unwrap()
}

async fn fetch(client: &Client<TokioConnector>, server: &Server) {
    let response = client
        .send(get(server), SendOptions::default())
        .await
        .unwrap();
    assert_eq!(&response.into_body().collect(16).await.unwrap()[..], b"hi");
}

#[test]
fn a_connection_that_is_not_listening_is_a_connect_error() {
    run(|handle| async move {
        let closed = start(&handle, Config::default()).await;
        let request = get(&closed);
        closed.shutdown(Duration::from_millis(100)).await;
        let client = Client::new(TokioConnector, &handle, ClientConfig::default());
        let error = client
            .send(request, SendOptions::default())
            .await
            .unwrap_err();
        assert!(matches!(error, HttpError::Connect(_)), "{error}");
    });
}

#[test]
fn a_request_without_an_authority_is_invalid() {
    run(|handle| async move {
        let client = Client::new(TokioConnector, &handle, ClientConfig::default());
        let request = Request::builder()
            .uri("/relative")
            .body(Body::empty())
            .unwrap();
        let error = client
            .send(request, SendOptions::default())
            .await
            .unwrap_err();
        assert!(matches!(error, HttpError::InvalidRequest(_)), "{error}");
    });
}

#[test]
fn a_connection_goes_back_to_the_pool_once_the_body_is_read() {
    run(|handle| async move {
        let server = start(&handle, Config::default()).await;
        let client = Client::new(TokioConnector, &handle, ClientConfig::default());
        assert_eq!(client.idle_connections(), 0);
        fetch(&client, &server).await;
        assert_eq!(client.idle_connections(), 1);
        fetch(&client, &server).await;
        assert_eq!(client.idle_connections(), 1);
        server.shutdown(Duration::from_secs(1)).await;
    });
}

#[test]
fn a_response_dropped_unread_does_not_return_its_connection() {
    run(|handle| async move {
        let server = start(&handle, Config::default()).await;
        let client = Client::new(TokioConnector, &handle, ClientConfig::default());
        let response = client
            .send(get(&server), SendOptions::default())
            .await
            .unwrap();
        drop(response);
        assert_eq!(client.idle_connections(), 0);
        fetch(&client, &server).await;
        server.shutdown(Duration::from_secs(1)).await;
    });
}

#[test]
fn an_idle_connection_past_its_timeout_is_not_reused() {
    run(|handle| async move {
        let listener = TcpListener::bind(([127, 0, 0, 1], 0).into()).await.unwrap();
        let peer_port = |_: Request<Body>, cx: RequestContext| async move {
            Response::new(Body::from(
                cx.remote_addr.map_or(0, |addr| addr.port()).to_string(),
            ))
        };
        let server = Server::bind(listener, peer_port, Config::default(), &handle).unwrap();
        let config = ClientConfig {
            idle_timeout: Duration::from_millis(50),
            ..ClientConfig::default()
        };
        let client = Client::new(TokioConnector, &handle, config);
        let port = |response: Response<Body>| async move {
            response.into_body().collect(16).await.unwrap()
        };
        let first = port(
            client
                .send(get(&server), SendOptions::default())
                .await
                .unwrap(),
        )
        .await;
        let reused = port(
            client
                .send(get(&server), SendOptions::default())
                .await
                .unwrap(),
        )
        .await;
        assert_eq!(first, reused, "a fresh idle connection is reused");
        handle
            .sleep_until(handle.now() + Duration::from_millis(150))
            .await;
        let after = port(
            client
                .send(get(&server), SendOptions::default())
                .await
                .unwrap(),
        )
        .await;
        assert_ne!(
            first, after,
            "a connection idle past its timeout was reused"
        );
        server.shutdown(Duration::from_secs(1)).await;
    });
}

#[test]
fn the_pool_keeps_at_most_the_configured_idle_connections_per_authority() {
    run(|handle| async move {
        let server = start(&handle, Config::default()).await;
        let config = ClientConfig {
            max_idle_per_authority: 2,
            ..ClientConfig::default()
        };
        let client = Arc::new(Client::new(TokioConnector, &handle, config));
        let mut tasks = Vec::new();
        for _ in 0..6 {
            let client = Arc::clone(&client);
            let request = get(&server);
            tasks.push(handle.spawn(async move {
                let response = client.send(request, SendOptions::default()).await.unwrap();
                response.into_body().collect(16).await.unwrap();
            }));
        }
        for task in tasks {
            task.await.unwrap();
        }
        assert!(
            client.idle_connections() <= 2,
            "{} idle",
            client.idle_connections()
        );
        server.shutdown(Duration::from_secs(1)).await;
    });
}

#[test]
fn a_server_answers_each_request_with_a_distinct_id() {
    run(|handle| async move {
        let listener = TcpListener::bind(([127, 0, 0, 1], 0).into()).await.unwrap();
        let echo_id = |_: Request<Body>, cx: RequestContext| async move {
            Response::new(Body::from(cx.request_id.to_string()))
        };
        let server = Server::bind(listener, echo_id, Config::default(), &handle).unwrap();
        let client = Client::new(TokioConnector, &handle, ClientConfig::default());
        let mut seen = std::collections::HashSet::new();
        for _ in 0..5 {
            let response = client
                .send(get(&server), SendOptions::default())
                .await
                .unwrap();
            let id = response.into_body().collect(16).await.unwrap();
            assert!(seen.insert(id), "a request id repeated");
        }
        server.shutdown(Duration::from_secs(1)).await;
    });
}

#[test]
fn an_idle_connection_to_an_authority_not_visited_again_is_dropped() {
    run(|handle| async move {
        let first = start(&handle, Config::default()).await;
        let second = start(&handle, Config::default()).await;
        let config = ClientConfig {
            idle_timeout: Duration::from_millis(50),
            ..ClientConfig::default()
        };
        let client = Client::new(TokioConnector, &handle, config);
        fetch(&client, &first).await;
        assert_eq!(client.idle_connections(), 1);
        handle
            .sleep_until(handle.now() + Duration::from_millis(150))
            .await;
        fetch(&client, &second).await;
        assert_eq!(
            client.idle_connections(),
            1,
            "the connection to the first server stayed in the pool past its idle timeout"
        );
        first.shutdown(Duration::from_secs(1)).await;
        second.shutdown(Duration::from_secs(1)).await;
    });
}
