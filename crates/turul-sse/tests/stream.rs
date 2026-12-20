//! Server-sent events over real connections on each backend.

macro_rules! suite {
    ($module:ident, $runtime:path, $transport:path) => {
        mod $module {
            use std::future::poll_fn;
            use std::pin::Pin;
            use std::sync::Arc;
            use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
            use std::time::Duration;
            use turul_http::conformance::Transport;
            use turul_http::hyper::{ClientConfig, Config};
            use turul_http::{Body, Handler, Request, RequestContext, Response, SendOptions, Uri};
            use turul_rt::RuntimeHandle;
            use turul_sse::{Decoder, Event, EventStream, Item, SendError, StreamConfig};

            fn run<F: std::future::Future>(check: impl FnOnce($transport) -> F) -> F::Output {
                let runtime = <$runtime>::multi_thread(4).expect("runtime builds");
                let transport = <$transport>::new(runtime.handle());
                let handle = runtime.handle();
                runtime.block_on(async move {
                    handle
                        .timeout(Duration::from_secs(30), check(transport))
                        .await
                        .expect("the test finished within its limit")
                })
            }

            struct EndedOnDrop(Arc<AtomicBool>);

            impl Drop for EndedOnDrop {
                fn drop(&mut self) {
                    self.0.store(true, Ordering::SeqCst);
                }
            }

            fn tick(index: usize) -> Event {
                Event {
                    id: Some(index.to_string()),
                    event: Some("tick".into()),
                    data: format!("number {index}"),
                    retry: None,
                }
            }

            async fn pause(milliseconds: u64) {
                let runtime = RuntimeHandle::current();
                runtime
                    .sleep_until(runtime.now() + Duration::from_millis(milliseconds))
                    .await;
            }

            fn uri(addr: std::net::SocketAddr) -> Uri {
                format!("http://{addr}/events").parse().unwrap()
            }

            /// Serves `/events`: `producer` runs on the request scope and feeds the stream.
            fn events_handler<P, Fut>(config: StreamConfig, producer: P) -> Arc<dyn Handler>
            where
                P: Fn(turul_sse::EventSender, RequestContext) -> Fut + Send + Sync + 'static,
                Fut: std::future::Future<Output = ()> + Send + 'static,
            {
                let producer = Arc::new(producer);
                Arc::new(move |_request: Request<Body>, cx: RequestContext| {
                    let producer = Arc::clone(&producer);
                    async move {
                        let (sender, body) = EventStream::channel(config, cx.shutdown());
                        cx.spawn(producer(sender, cx.clone()));
                        let mut response = Response::new(body);
                        response
                            .headers_mut()
                            .insert("content-type", "text/event-stream".parse().unwrap());
                        response
                    }
                })
            }

            async fn read_events(mut body: Body, want: usize) -> (Vec<Event>, String) {
                let mut decoder = Decoder::new();
                let mut events = Vec::new();
                let mut raw = String::new();
                while events.len() < want {
                    let Some(frame) =
                        poll_fn(|cx| http_body::Body::poll_frame(Pin::new(&mut body), cx)).await
                    else {
                        break;
                    };
                    let Ok(data) = frame.expect("frame").into_data() else {
                        continue;
                    };
                    raw.push_str(&String::from_utf8_lossy(&data));
                    for item in decoder.push(data).unwrap() {
                        if let Item::Event(event) = item {
                            events.push(event);
                        }
                    }
                }
                (events, raw)
            }

            #[test]
            fn events_arrive_in_order_through_a_real_connection() {
                run(|transport| async move {
                    let handler =
                        events_handler(StreamConfig::default(), |sender, _cx| async move {
                            for index in 0..5 {
                                sender.send(&tick(index)).await.unwrap();
                            }
                        });
                    let server = transport.serve(handler, Config::default()).await.unwrap();
                    let client = transport.client(ClientConfig::default());
                    let response = client
                        .send(
                            Request::builder()
                                .uri(uri(server.local_addr()))
                                .body(Body::empty())
                                .unwrap(),
                            SendOptions::default(),
                        )
                        .await
                        .unwrap();
                    assert_eq!(response.headers()["content-type"], "text/event-stream");
                    let (events, _) = read_events(response.into_body(), 5).await;
                    assert_eq!(events, (0..5).map(tick).collect::<Vec<_>>());
                    server.shutdown(Duration::from_secs(1)).await;
                });
            }

            /// The published streaming operations of both protocols are POST requests, so the stream is decoded from
            /// the response to one.
            #[test]
            fn a_post_request_is_answered_with_an_event_stream() {
                run(|transport| async move {
                    let handler: Arc<dyn Handler> =
                        Arc::new(|request: Request<Body>, cx: RequestContext| async move {
                            assert_eq!(request.method(), turul_http::Method::POST);
                            let text = request.into_body().collect(1024).await.expect("a body");
                            let (sender, body) =
                                EventStream::channel(StreamConfig::default(), cx.shutdown());
                            cx.spawn(async move {
                                for index in 0..3 {
                                    let event = Event {
                                        id: Some(index.to_string()),
                                        event: Some("echo".into()),
                                        data: format!("{}:{index}", String::from_utf8_lossy(&text)),
                                        retry: None,
                                    };
                                    sender.send(&event).await.unwrap();
                                }
                            });
                            let mut response = Response::new(body);
                            response
                                .headers_mut()
                                .insert("content-type", "text/event-stream".parse().unwrap());
                            response
                        });
                    let server = transport.serve(handler, Config::default()).await.unwrap();
                    let client = transport.client(ClientConfig::default());
                    let response = client
                        .send(
                            Request::builder()
                                .method("POST")
                                .uri(uri(server.local_addr()))
                                .body(Body::from("question"))
                                .unwrap(),
                            SendOptions::default(),
                        )
                        .await
                        .unwrap();
                    assert_eq!(response.headers()["content-type"], "text/event-stream");
                    let (events, _) = read_events(response.into_body(), 3).await;
                    let expected: Vec<Event> = (0..3)
                        .map(|index| Event {
                            id: Some(index.to_string()),
                            event: Some("echo".into()),
                            data: format!("question:{index}"),
                            retry: None,
                        })
                        .collect();
                    assert_eq!(events, expected);
                    server.shutdown(Duration::from_secs(1)).await;
                });
            }

            #[test]
            fn an_idle_stream_sends_keep_alive_comments() {
                run(|transport| async move {
                    let config = StreamConfig {
                        keep_alive: Duration::from_millis(50),
                        ..StreamConfig::default()
                    };
                    let handler = events_handler(config, |sender, _cx| async move {
                        pause(400).await;
                        sender.send(&tick(0)).await.unwrap();
                    });
                    let server = transport.serve(handler, Config::default()).await.unwrap();
                    let client = transport.client(ClientConfig::default());
                    let response = client
                        .send(
                            Request::builder()
                                .uri(uri(server.local_addr()))
                                .body(Body::empty())
                                .unwrap(),
                            SendOptions::default(),
                        )
                        .await
                        .unwrap();
                    let (events, raw) = read_events(response.into_body(), 1).await;
                    assert_eq!(events, [tick(0)]);
                    let comments = raw.matches(": keep-alive").count();
                    assert!(
                        comments >= 3,
                        "expected several keep-alives in 400 ms, saw {comments}"
                    );
                    server.shutdown(Duration::from_secs(1)).await;
                });
            }

            #[test]
            fn a_client_that_leaves_ends_the_producer() {
                run(|transport| async move {
                    let ended = Arc::new(AtomicBool::new(false));
                    let sent = Arc::new(AtomicUsize::new(0));
                    let (flag, count) = (Arc::clone(&ended), Arc::clone(&sent));
                    let handler = events_handler(StreamConfig::default(), move |sender, _cx| {
                        let (flag, count) = (Arc::clone(&flag), Arc::clone(&count));
                        async move {
                            // Set when the producer ends, whether it noticed or was cancelled with the request.
                            let _ended = EndedOnDrop(flag);
                            let mut index = 0;
                            while sender.send(&tick(index)).await.is_ok() {
                                count.fetch_add(1, Ordering::SeqCst);
                                index += 1;
                                pause(5).await;
                            }
                        }
                    });
                    let server = transport.serve(handler, Config::default()).await.unwrap();
                    let mut io = transport.connect(server.local_addr()).await.unwrap();
                    raw_write(&mut io, b"GET /events HTTP/1.1\r\nHost: t\r\n\r\n").await;
                    while sent.load(Ordering::SeqCst) < 3 {
                        pause(5).await;
                    }
                    drop(io);
                    for _ in 0..200 {
                        if ended.load(Ordering::SeqCst) {
                            break;
                        }
                        pause(10).await;
                    }
                    assert!(
                        ended.load(Ordering::SeqCst),
                        "the producer kept running after the client left"
                    );
                    server.shutdown(Duration::from_secs(1)).await;
                });
            }

            async fn raw_write(io: &mut Box<dyn turul_http::conformance::RawIo>, data: &[u8]) {
                let mut written = 0;
                while written < data.len() {
                    written += poll_fn(|cx| Pin::new(&mut **io).poll_write(cx, &data[written..]))
                        .await
                        .unwrap();
                }
            }

            #[test]
            fn a_client_that_stops_reading_is_cut_off_and_sees_an_error_not_a_clean_end() {
                run(|transport| async move {
                    let outcome = Arc::new(std::sync::Mutex::new(None));
                    let slot = Arc::clone(&outcome);
                    let config = StreamConfig {
                        capacity: 2,
                        send_grace: Duration::from_millis(300),
                        keep_alive: Duration::from_secs(60),
                        ..StreamConfig::default()
                    };
                    let handler = events_handler(config, move |sender, _cx| {
                        let slot = Arc::clone(&slot);
                        async move {
                            let big = Event {
                                data: "x".repeat(32 * 1024),
                                ..Event::default()
                            };
                            let result = loop {
                                if let Err(error) = sender.send(&big).await {
                                    break error;
                                }
                            };
                            *slot.lock().unwrap() = Some(matches!(result, SendError::SlowClient));
                        }
                    });
                    let server = transport.serve(handler, Config::default()).await.unwrap();
                    let mut io = transport.connect(server.local_addr()).await.unwrap();
                    raw_write(&mut io, b"GET /events HTTP/1.1\r\nHost: t\r\n\r\n").await;
                    for _ in 0..300 {
                        if outcome.lock().unwrap().is_some() {
                            break;
                        }
                        pause(20).await;
                    }
                    assert_eq!(
                        *outcome.lock().unwrap(),
                        Some(true),
                        "the slow client was not cut off"
                    );

                    // Now read what the server sent: the connection must end without the chunked stream's terminating chunk.
                    let mut all = Vec::new();
                    let mut buffer = vec![0u8; 64 * 1024];
                    loop {
                        match poll_fn(|cx| Pin::new(&mut *io).poll_read(cx, &mut buffer)).await {
                            Ok(0) | Err(_) => break,
                            Ok(read) => all.extend_from_slice(&buffer[..read]),
                        }
                    }
                    assert!(
                        !all.ends_with(b"0\r\n\r\n"),
                        "the cut-off stream ended as if it had finished"
                    );
                    server.shutdown(Duration::from_secs(1)).await;
                });
            }

            #[test]
            fn shutdown_ends_a_stream_cleanly() {
                run(|transport| async move {
                    let handler =
                        events_handler(StreamConfig::default(), |sender, cx| async move {
                            sender.send(&tick(0)).await.unwrap();
                            cx.cancelled().await;
                        });
                    let server = transport.serve(handler, Config::default()).await.unwrap();
                    let client = transport.client(ClientConfig::default());
                    let response = client
                        .send(
                            Request::builder()
                                .uri(uri(server.local_addr()))
                                .body(Body::empty())
                                .unwrap(),
                            SendOptions::default(),
                        )
                        .await
                        .unwrap();
                    let reader =
                        RuntimeHandle::current().spawn(read_events(response.into_body(), 10));
                    pause(100).await;
                    server.shutdown(Duration::from_secs(10)).await;
                    let (events, _) = reader.await.unwrap();
                    assert_eq!(
                        events,
                        [tick(0)],
                        "the stream did not end cleanly with the events it had sent"
                    );
                });
            }

            #[test]
            fn an_event_over_the_limit_is_refused_to_the_sender() {
                run(|_transport| async move {
                    let config = StreamConfig {
                        limits: turul_http::Limits {
                            max_sse_event_bytes: 64,
                            ..turul_http::Limits::default()
                        },
                        ..StreamConfig::default()
                    };
                    let (sender, _body) =
                        EventStream::channel(config, &turul_rt::CancellationToken::new());
                    let error = sender
                        .send(&Event {
                            data: "y".repeat(100),
                            ..Event::default()
                        })
                        .await
                        .unwrap_err();
                    assert!(matches!(error, SendError::Encode(_)));
                });
            }
        }
    };
}

suite!(
    tokio,
    turul_rt_tokio::Runtime,
    turul_http::conformance::TokioTransport
);
suite!(
    native,
    turul_rt_native::Runtime,
    turul_http::conformance::NativeTransport
);
