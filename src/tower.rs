//! Tower service instrumentation. Readiness and the actual service future are delegated.
use crate::{
    http_context::{DeferredHeaders, RequestLifecycle},
    Client, Context, HttpOptions, RequestBodySnapshot, RequestSnapshot,
};
use ::tower::{Layer, Service};
use http::{Request, Response};
use http_body::{Body, Frame, SizeHint};
use std::{
    future::Future,
    pin::Pin,
    task::{Context as TaskContext, Poll},
};

#[derive(Clone)]
pub struct DebugBundleLayer {
    client: Client,
    options: HttpOptions,
    framework: &'static str,
}
impl DebugBundleLayer {
    pub fn new(client: Client) -> Self {
        Self {
            client,
            options: HttpOptions::default(),
            framework: "tower",
        }
    }
    pub fn with_options(mut self, options: HttpOptions) -> Self {
        self.options = options.normalized();
        self
    }
    #[cfg(feature = "axum")]
    pub(crate) fn axum(client: Client) -> Self {
        Self {
            framework: "axum",
            ..Self::new(client)
        }
    }
}
impl<S> Layer<S> for DebugBundleLayer {
    type Service = DebugBundleService<S>;
    fn layer(&self, inner: S) -> Self::Service {
        DebugBundleService {
            inner,
            layer: self.clone(),
        }
    }
}
#[derive(Clone)]
pub struct DebugBundleService<S> {
    inner: S,
    layer: DebugBundleLayer,
}
impl<S, I, O> Service<Request<I>> for DebugBundleService<S>
where
    S: Service<Request<I>, Response = Response<O>>,
    O: Body,
{
    type Response = Response<InstrumentedBody<O>>;
    type Error = S::Error;
    type Future = ResponseFuture<S::Future>;
    fn poll_ready(&mut self, cx: &mut TaskContext<'_>) -> Poll<Result<(), Self::Error>> {
        self.inner.poll_ready(cx)
    }
    fn call(&mut self, mut request: Request<I>) -> Self::Future {
        let nested = request
            .extensions()
            .get::<Context>()
            .is_some_and(|context| self.layer.client.same_http_client(context));
        let raw_path = request
            .uri()
            .path_and_query()
            .map_or("/", |path| path.as_str());
        let lifecycle = if nested
            || !self
                .layer
                .client
                .http_eligible(raw_path, &self.layer.options)
        {
            None
        } else {
            let mut raw_headers = Vec::new();
            let mut bytes = 0usize;
            for (key, value) in request.headers().iter().take(32) {
                if key.as_str() == "x-debugbundle-probe-trigger" {
                    continue;
                }
                let Ok(text) = value.to_str() else {
                    continue;
                };
                if key.as_str().len() > 128 || text.len() > 2048 {
                    continue;
                }
                bytes += key.as_str().len() + text.len();
                if bytes > 8192 {
                    break;
                }
                raw_headers.push((key.clone(), value.clone()));
            }
            let deferred_headers = if raw_headers.is_empty() {
                DeferredHeaders::Empty
            } else {
                DeferredHeaders::Tower(raw_headers)
            };
            #[cfg(feature = "axum")]
            let route = request
                .extensions()
                .get::<::axum::extract::MatchedPath>()
                .map(|path| path.as_str().to_owned());
            #[cfg(not(feature = "axum"))]
            let route = None;
            let snapshot = RequestSnapshot {
                method: request.method().as_str().into(),
                path: crate::http_context::bounded_target(raw_path),
                route_template: route,
                body: request
                    .extensions()
                    .get::<RequestBodySnapshot>()
                    .map(|snapshot| snapshot.0.clone()),
                ..RequestSnapshot::default()
            };
            let incoming_trace = request.headers().get("x-debugbundle-trace-id");
            let has_incoming_trace = incoming_trace.is_some();
            self.layer.client.begin_http(
                snapshot,
                deferred_headers,
                bytes,
                incoming_trace.and_then(|value| value.to_str().ok()),
                has_incoming_trace,
                request
                    .headers()
                    .get("x-request-id")
                    .and_then(|value| value.to_str().ok()),
                self.layer.framework,
                &self.layer.options,
            )
        };
        if let Some(scope) = &lifecycle {
            self.layer.client.bind_http_trigger(
                &scope.owner.handle(),
                request
                    .headers()
                    .get("x-debugbundle-probe-trigger")
                    .map(|value| value.to_str().unwrap_or("")),
                request.uri().query(),
            );
            request.extensions_mut().insert(scope.context());
        } else if request.extensions().get::<Context>().is_none() {
            request.extensions_mut().insert(Context::default());
        }
        let future = if let Some(scope) = &lifecycle {
            scope.owner.handle().run(|| self.inner.call(request))
        } else {
            self.inner.call(request)
        };
        ResponseFuture {
            future: Box::pin(future),
            lifecycle,
        }
    }
}
pub struct ResponseFuture<F> {
    future: Pin<Box<F>>,
    lifecycle: Option<RequestLifecycle>,
}
impl<F, B, E> Future for ResponseFuture<F>
where
    F: Future<Output = Result<Response<B>, E>>,
    B: Body,
{
    type Output = Result<Response<InstrumentedBody<B>>, E>;
    fn poll(self: Pin<&mut Self>, cx: &mut TaskContext<'_>) -> Poll<Self::Output> {
        let this = self.get_mut();
        let result = if let Some(scope) = &this.lifecycle {
            scope.owner.handle().run(|| this.future.as_mut().poll(cx))
        } else {
            this.future.as_mut().poll(cx)
        };
        match result {
            Poll::Pending => Poll::Pending,
            Poll::Ready(Err(error)) => {
                if let Some(scope) = this.lifecycle.take() {
                    scope.error(&error);
                }
                Poll::Ready(Err(error))
            }
            Poll::Ready(Ok(mut response)) => {
                if let Some(scope) = &this.lifecycle {
                    scope.headers(response.status().as_u16(), None);
                    if let Some(value) = scope
                        .response_trace()
                        .and_then(|trace| http::HeaderValue::from_str(&trace).ok())
                    {
                        response
                            .headers_mut()
                            .insert("x-debugbundle-trace-id", value);
                    }
                }
                let lifecycle = this.lifecycle.take();
                Poll::Ready(Ok(response.map(|body| InstrumentedBody {
                    inner: Box::pin(body),
                    lifecycle,
                })))
            }
        }
    }
}
pub struct InstrumentedBody<B> {
    inner: Pin<Box<B>>,
    lifecycle: Option<RequestLifecycle>,
}
impl<B: Body> Body for InstrumentedBody<B> {
    type Data = B::Data;
    type Error = B::Error;
    fn poll_frame(
        self: Pin<&mut Self>,
        cx: &mut TaskContext<'_>,
    ) -> Poll<Option<Result<Frame<Self::Data>, Self::Error>>> {
        let this = self.get_mut();
        let result = if let Some(scope) = &this.lifecycle {
            scope
                .owner
                .handle()
                .run(|| this.inner.as_mut().poll_frame(cx))
        } else {
            this.inner.as_mut().poll_frame(cx)
        };
        match &result {
            Poll::Ready(Some(Err(error))) => {
                if let Some(scope) = this.lifecycle.take() {
                    scope.error(error);
                }
            }
            Poll::Ready(None) => {
                this.lifecycle.take();
            }
            _ => {}
        }
        result
    }
    fn is_end_stream(&self) -> bool {
        self.inner.is_end_stream()
    }
    fn size_hint(&self) -> SizeHint {
        self.inner.size_hint()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        delivery::{Transport, TransportFailure, TransportResponse},
        Config, ExceptionSnapshot,
    };
    use ::tower::ServiceExt;
    use http::StatusCode;
    use std::{
        future::{ready, Ready},
        sync::{Arc, Mutex},
        time::Duration,
    };

    #[derive(Default)]
    struct CaptureTransport(Mutex<Vec<serde_json::Value>>);
    impl Transport for CaptureTransport {
        fn send(&self, body: &[u8], _: Duration) -> Result<TransportResponse, TransportFailure> {
            let value: serde_json::Value = serde_json::from_slice(body).unwrap();
            let events = value["events"].as_array().unwrap();
            self.0.lock().unwrap().extend(events.iter().cloned());
            Ok(TransportResponse {
                status: 202,
                body: Some(
                    serde_json::json!({"accepted": events.len(), "rejected": 0, "errors": []}),
                ),
                retry_after: None,
            })
        }
    }

    struct EmptyBody;
    impl Body for EmptyBody {
        type Data = std::io::Cursor<Vec<u8>>;
        type Error = std::convert::Infallible;
        fn poll_frame(
            self: Pin<&mut Self>,
            _: &mut TaskContext<'_>,
        ) -> Poll<Option<Result<Frame<Self::Data>, Self::Error>>> {
            Poll::Ready(None)
        }
    }

    struct TestService {
        status: StatusCode,
        client: Option<Client>,
        observed: Arc<Mutex<Option<Context>>>,
    }
    impl Service<Request<()>> for TestService {
        type Response = Response<EmptyBody>;
        type Error = std::convert::Infallible;
        type Future = Ready<Result<Self::Response, Self::Error>>;
        fn poll_ready(&mut self, _: &mut TaskContext<'_>) -> Poll<Result<(), Self::Error>> {
            Poll::Ready(Ok(()))
        }
        fn call(&mut self, request: Request<()>) -> Self::Future {
            let context = request.extensions().get::<Context>().unwrap().clone();
            if let Some(client) = &self.client {
                client.capture_exception(
                    &ExceptionSnapshot::new("InHandlerError", "captured during 200 ok"),
                    &context,
                );
            }
            *self.observed.lock().unwrap() = Some(context);
            ready(Ok(Response::builder()
                .status(self.status)
                .body(EmptyBody)
                .unwrap()))
        }
    }

    fn test_client(transport: Arc<CaptureTransport>, propagate: bool) -> Client {
        let mut config = Config::new("synthetic", "tower-unit");
        config.transport = Some(transport);
        config.batch_size = 100;
        config.flush_interval = Duration::from_secs(60);
        config.propagate_response_trace_header = propagate;
        Client::new(config)
    }

    #[tokio::test]
    async fn tower_defers_header_map_allocation_on_200_ok_and_materializes_when_captured() {
        let transport = Arc::new(CaptureTransport::default());
        let client = test_client(transport.clone(), false);

        // 1. 200 OK without exception: headers are never materialized into a JSON map.
        let observed = Arc::new(Mutex::new(None));
        let response = DebugBundleLayer::new(client.clone())
            .with_options(HttpOptions {
                framework_version: None,
                excluded_paths: vec!["/health".into()],
            })
            .layer(TestService {
                status: StatusCode::OK,
                client: None,
                observed: observed.clone(),
            })
            .oneshot(
                Request::builder()
                    .uri("/orders")
                    .header("authorization", "Bearer SYNTHETIC_SECRET")
                    .header("x-custom", "safe-value")
                    .header("x-debugbundle-probe-trigger", "dbundle_probe_secret")
                    .body(())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        assert!(response.headers().get("x-debugbundle-trace-id").is_none());
        let data = observed
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .http
            .clone()
            .unwrap();
        assert!(!data.headers_materialized());
        drop(response);
        assert!(!data.headers_materialized());

        // 2. Excluded path skips HTTP request instrumentation entirely.
        let excluded_observed = Arc::new(Mutex::new(None));
        let excluded_response = DebugBundleLayer::new(client.clone())
            .with_options(HttpOptions {
                framework_version: None,
                excluded_paths: vec!["/health".into()],
            })
            .layer(TestService {
                status: StatusCode::OK,
                client: None,
                observed: excluded_observed.clone(),
            })
            .oneshot(
                Request::builder()
                    .uri("/health")
                    .header("authorization", "Bearer SYNTHETIC_SECRET")
                    .body(())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(excluded_response.status(), 200);
        assert!(excluded_observed
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .http
            .is_none());

        // 3. 500 failure materializes and redacts headers lazily for request_event.
        let failed_observed = Arc::new(Mutex::new(None));
        let failed_response = DebugBundleLayer::new(client.clone())
            .layer(TestService {
                status: StatusCode::INTERNAL_SERVER_ERROR,
                client: None,
                observed: failed_observed.clone(),
            })
            .oneshot(
                Request::builder()
                    .uri("/checkout")
                    .header("authorization", "Bearer SYNTHETIC_SECRET")
                    .header("x-custom", "safe-value")
                    .header("x-debugbundle-probe-trigger", "dbundle_probe_secret")
                    .body(())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(failed_response.status(), 500);
        let failed_data = failed_observed
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .http
            .clone()
            .unwrap();
        assert!(failed_data.headers_materialized());
        drop(failed_response);

        // 4. 200 OK with exception captured in handler materializes headers for backend_exception.
        let exc_observed = Arc::new(Mutex::new(None));
        let exc_response = DebugBundleLayer::new(client.clone())
            .layer(TestService {
                status: StatusCode::OK,
                client: Some(client.clone()),
                observed: exc_observed.clone(),
            })
            .oneshot(
                Request::builder()
                    .uri("/partial")
                    .header("authorization", "Bearer SYNTHETIC_SECRET")
                    .header("x-custom", "exc-safe")
                    .body(())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(exc_response.status(), 200);
        let exc_data = exc_observed
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .http
            .clone()
            .unwrap();
        assert!(exc_data.headers_materialized());
        drop(exc_response);

        assert!(client.flush_async(Duration::from_secs(2)).await.drained);
        let events = transport.0.lock().unwrap();
        assert_eq!(events.len(), 2);
        let req_event = events
            .iter()
            .find(|event| event["event_type"] == "request_event")
            .unwrap();
        assert_eq!(
            req_event["payload"]["headers"]["authorization"],
            "[REDACTED]"
        );
        assert_eq!(req_event["payload"]["headers"]["x-custom"], "safe-value");
        assert!(req_event["payload"]["headers"]
            .get("x-debugbundle-probe-trigger")
            .is_none());
        let exc_event = events
            .iter()
            .find(|event| event["event_type"] == "backend_exception")
            .unwrap();
        assert_eq!(
            exc_event["payload"]["request"]["headers"]["authorization"],
            "[REDACTED]"
        );
        assert_eq!(
            exc_event["payload"]["request"]["headers"]["x-custom"],
            "exc-safe"
        );
        assert!(!serde_json::to_string(&*events)
            .unwrap()
            .contains("SYNTHETIC_SECRET"));
    }
}
