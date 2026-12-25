use super::Client;
use crate::{
    http_context::{DeferredHeaders, HttpOptions, RequestData, RequestLifecycle},
    Context, OperationKind, OperationOptions, RequestSnapshot,
};
use serde_json::{json, Value};
use std::sync::{atomic::Ordering, Arc};

impl Client {
    pub(crate) fn http_eligible(&self, raw_path: &str, options: &HttpOptions) -> bool {
        let Some(inner) = self.inner.as_ref() else {
            return false;
        };
        if inner.stopped.load(Ordering::Acquire) || crate::runtime::internal() {
            return false;
        }
        let path = if raw_path.len() > 16384 {
            "/[withheld]"
        } else {
            raw_path.split(['?', '#']).next().unwrap_or("/")
        };
        let ingest = url::Url::parse(&inner.config.endpoint).ok();
        !(path == "/debugbundle/browser"
            || path == "/v1/sdk/config"
            || ingest.as_ref().is_some_and(|url| url.path() == path)
            || options
                .excluded_paths
                .iter()
                .any(|excluded| excluded == path))
    }
    pub(crate) fn materialize_http_headers(&self, data: &RequestData) -> Value {
        self.inner
            .as_ref()
            .map(|inner| data.materialize_headers(&inner.privacy))
            .unwrap_or_else(|| json!({}))
    }
    pub(crate) fn bind_http_trigger(
        &self,
        operation: &crate::OperationContext,
        header: Option<&str>,
        query: Option<&str>,
    ) {
        // Read only this request's bounded token. A present invalid header must
        // not activate the query fallback, and neither source enters context.
        let query_token = if header.is_none() {
            query
                .filter(|query| query.len() <= 16384)
                .and_then(|query| {
                    url::form_urlencoded::parse(query.as_bytes())
                        .take(256)
                        .find(|(key, _)| key == "_debug_probe")
                        .map(|(_, value)| value)
                })
        } else {
            None
        };
        self.bind_probe_trigger(operation, header, query_token.as_deref());
    }
    #[cfg(any(feature = "axum", feature = "actix-web"))]
    pub(crate) fn http_response_status(&self, context: &Context, status: u16) {
        if self.same_http_client(context) {
            if let Some(request) = &context.http {
                request.status.store(status, Ordering::Release);
            }
        }
    }
    pub(crate) fn same_http_client(&self, context: &Context) -> bool {
        self.inner.as_ref().is_some_and(|inner| {
            context.http.is_some()
                && context
                    .operation
                    .as_ref()
                    .is_some_and(|op| op.matches(&inner.operations))
        })
    }
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn begin_http(
        &self,
        mut snapshot: RequestSnapshot,
        deferred_headers: DeferredHeaders,
        header_bytes: usize,
        trace: Option<&str>,
        has_incoming_trace: bool,
        request_id: Option<&str>,
        framework: &'static str,
        options: &HttpOptions,
    ) -> Option<RequestLifecycle> {
        let inner = self.inner.as_ref()?;
        if !self.http_eligible(&snapshot.path, options) {
            return None;
        }
        if snapshot.path.len() > 16384 {
            snapshot.path = "/[withheld]".into();
        }
        let path = snapshot.path.split(['?', '#']).next().unwrap_or("/");
        // Contention must not turn a native Context extractor into a rejection.
        // An unavailable snapshot uses the conservative initial policy.
        let (client_errors, all) = inner
            .state
            .try_lock()
            .ok()
            .map(|state| {
                (
                    std::array::from_fn(|index| {
                        state
                            .policy
                            .immediate(400 + index as u16, path, &snapshot.method)
                    }),
                    state.policy.requests == "all",
                )
            })
            .unwrap_or(([false; 100], false));
        snapshot.method = if snapshot.method.len() <= 16
            && snapshot.method.bytes().all(|b| b.is_ascii_uppercase())
        {
            snapshot.method
        } else {
            "UNKNOWN".into()
        };
        let absolute = format!("https://request.invalid{}", snapshot.path);
        snapshot.path = inner
            .privacy
            .text(&absolute)
            .strip_prefix("https://request.invalid")
            .unwrap_or("/[withheld]")
            .to_owned();
        snapshot.route_template = snapshot
            .route_template
            .filter(|route| route.len() <= 2048)
            .map(|route| inner.privacy.text(&route));
        snapshot.body = snapshot
            .body
            .as_ref()
            .and_then(|body| inner.privacy.protect(body))
            .filter(|body| crate::wire::canonical_size(body).is_some_and(|bytes| bytes <= 8192));
        let data = Arc::new(RequestData::new(
            snapshot,
            framework,
            options.framework_version.clone(),
            all,
            client_errors,
            deferred_headers,
            header_bytes,
        ));
        let mut context = Context::default();
        context.http = Some(data.clone());
        if let Some(id) = request_id {
            context = context.with_request_id(id);
        }
        if !context.correlation.contains_key("request_id") {
            if let Some(id) = crate::identity::fresh() {
                context = context.with_request_id(&id);
            }
        }
        let owner = self.start_operation(OperationOptions {
            kind: OperationKind::Request,
            name: data
                .snapshot
                .route_template
                .clone()
                .unwrap_or_else(|| data.snapshot.path.split('?').next().unwrap_or("/").into()),
            trace_id: trace.and_then(crate::operations::trace_id),
            context,
            ..OperationOptions::default()
        });
        let emit_response_trace =
            inner.config.propagate_response_trace_header || has_incoming_trace;
        owner
            .is_active()
            .then(|| RequestLifecycle::new(self.clone(), owner, data, emit_response_trace))
    }
}
