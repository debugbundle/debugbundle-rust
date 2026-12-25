//! Shared owned HTTP metadata; native streams and native HTTP types stay in adapters.
use crate::{privacy::Privacy, Client, Context, Operation, RequestSnapshot};
use serde_json::{json, Map, Value};
use std::{
    sync::{
        atomic::{AtomicU16, Ordering},
        Arc, Mutex,
    },
    time::Instant,
};

/// An explicit already-parsed primitive snapshot. Middleware never reads a body.
#[derive(Clone, Debug)]
pub struct RequestBodySnapshot(pub(crate) Value);
impl RequestBodySnapshot {
    pub fn new(value: &Value) -> Option<Self> {
        // Check the source as well as its protected result: truncation is not opt-in.
        if !crate::wire::preflight(value) || crate::wire::canonical_size(value)? > 8192 {
            return None;
        }
        let value = crate::model::protected(value)?;
        (crate::wire::canonical_size(&value)? <= 8192).then_some(Self(value))
    }
}

pub(crate) fn bounded_target(value: &str) -> String {
    if value.len() > 16384 {
        "/[withheld]".into()
    } else {
        value.to_owned()
    }
}

#[derive(Clone, Debug, Default)]
pub struct HttpOptions {
    /// Supply the actual resolved framework version, for example from build metadata.
    pub framework_version: Option<String>,
    /// Exact additional paths excluded from request instrumentation.
    pub excluded_paths: Vec<String>,
}
impl HttpOptions {
    pub(crate) fn normalized(mut self) -> Self {
        self.framework_version = self.framework_version.filter(|version| {
            !version.is_empty()
                && version.len() <= 64
                && version
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b".-+_".contains(&b))
        });
        self.excluded_paths.truncate(64);
        self.excluded_paths.retain(|path| {
            path.len() <= 2048 && path.starts_with('/') && !path.contains(['?', '#'])
        });
        self
    }
}

/// Defers `serde_json::Map` allocation and header redaction until a request
/// actually emits a `request_event` or a `backend_exception` captures context.
#[derive(Debug, Default)]
pub(crate) enum DeferredHeaders {
    #[default]
    Empty,
    #[cfg(feature = "tower")]
    Tower(Vec<(::http::HeaderName, ::http::HeaderValue)>),
    #[cfg(feature = "actix-web")]
    Actix(
        Vec<(
            ::actix_web::http::header::HeaderName,
            ::actix_web::http::header::HeaderValue,
        )>,
    ),
    Materialized(Value),
}

#[derive(Debug)]
pub(crate) struct RequestData {
    pub snapshot: RequestSnapshot,
    pub framework: &'static str,
    pub version: Option<String>,
    pub status: AtomicU16,
    pub all: bool,
    pub client_errors: [bool; 100],
    header_bytes: usize,
    headers: Mutex<DeferredHeaders>,
}
impl RequestData {
    pub(crate) fn new(
        snapshot: RequestSnapshot,
        framework: &'static str,
        version: Option<String>,
        all: bool,
        client_errors: [bool; 100],
        deferred_headers: DeferredHeaders,
        header_bytes: usize,
    ) -> Self {
        Self {
            snapshot,
            framework,
            version,
            status: AtomicU16::new(0),
            all,
            client_errors,
            header_bytes,
            headers: Mutex::new(deferred_headers),
        }
    }
    pub fn retained_bytes(&self) -> usize {
        self.snapshot.method.len()
            + self.snapshot.path.len()
            + self.snapshot.route_template.as_ref().map_or(0, String::len)
            + self.header_bytes
            + self
                .snapshot
                .body
                .as_ref()
                .and_then(crate::wire::canonical_size)
                .unwrap_or(0)
            + self.version.as_ref().map_or(0, String::len)
            + 256
    }
    pub fn selected(&self, status: u16) -> bool {
        self.all
            || status >= 500
            || (400..500).contains(&status) && self.client_errors[usize::from(status - 400)]
    }
    pub(crate) fn materialize_headers(&self, privacy: &Privacy) -> Value {
        let Ok(mut slot) = self.headers.try_lock() else {
            return json!({});
        };
        if let DeferredHeaders::Materialized(value) = &*slot {
            return value.clone();
        }
        let raw = std::mem::take(&mut *slot);
        let protected = match raw {
            DeferredHeaders::Empty => json!({}),
            DeferredHeaders::Materialized(value) => value,
            #[cfg(feature = "tower")]
            DeferredHeaders::Tower(entries) => {
                let mut map = Map::new();
                for (key, value) in entries {
                    if let Ok(text) = value.to_str() {
                        map.insert(key.as_str().into(), Value::String(text.into()));
                    }
                }
                protect_header_map(privacy, Value::Object(map))
            }
            #[cfg(feature = "actix-web")]
            DeferredHeaders::Actix(entries) => {
                let mut map = Map::new();
                for (key, value) in entries {
                    if let Ok(text) = value.to_str() {
                        map.insert(key.as_str().into(), Value::String(text.into()));
                    }
                }
                protect_header_map(privacy, Value::Object(map))
            }
        };
        *slot = DeferredHeaders::Materialized(protected.clone());
        protected
    }
    pub(crate) fn clear_unmaterialized_headers(&self) {
        if let Ok(mut slot) = self.headers.try_lock() {
            if !matches!(*slot, DeferredHeaders::Materialized(_)) {
                *slot = DeferredHeaders::Empty;
            }
        }
    }
    #[cfg(test)]
    pub(crate) fn headers_materialized(&self) -> bool {
        self.headers
            .try_lock()
            .is_ok_and(|slot| matches!(*slot, DeferredHeaders::Materialized(_)))
    }
}

fn protect_header_map(privacy: &Privacy, raw: Value) -> Value {
    privacy
        .protect(&raw)
        .filter(Value::is_object)
        .filter(|value| crate::wire::canonical_size(value).is_some_and(|bytes| bytes <= 8192))
        .unwrap_or_else(|| json!({}))
}

pub(crate) struct RequestLifecycle {
    client: Client,
    pub owner: Operation,
    pub data: Arc<RequestData>,
    started: Instant,
    emit_response_trace: bool,
}
impl Drop for RequestLifecycle {
    fn drop(&mut self) {
        self.data.clear_unmaterialized_headers();
    }
}
impl RequestLifecycle {
    pub(crate) fn new(
        client: Client,
        owner: Operation,
        data: Arc<RequestData>,
        emit_response_trace: bool,
    ) -> Self {
        Self {
            client,
            owner,
            data,
            started: Instant::now(),
            emit_response_trace,
        }
    }
    pub(crate) fn context(&self) -> Context {
        self.owner.context()
    }
    pub(crate) fn headers(&self, status: u16, route: Option<&str>) {
        self.data.status.store(status, Ordering::Release);
        if !self.data.selected(status) {
            return;
        }
        let mut snapshot = self.data.snapshot.clone();
        snapshot.headers = self.client.materialize_http_headers(&self.data);
        snapshot.status = status;
        snapshot.duration_ms = self.started.elapsed().as_secs_f64() * 1000.0;
        if let Some(route) = route.filter(|route| route.len() <= 2048) {
            snapshot.route_template = Some(crate::model::text(route, 2048));
        }
        self.client.capture_request(&snapshot, &self.context());
    }
    pub(crate) fn error<E: ?Sized>(&self, _: &E) {
        let mut snapshot = crate::ExceptionSnapshot::new(
            std::any::type_name::<E>(),
            "Error details unavailable without a safe snapshot",
        );
        snapshot.mark_unsafe();
        self.client.capture_exception(&snapshot, &self.context());
    }
    pub(crate) fn response_trace(&self) -> Option<String> {
        if !self.emit_response_trace {
            return None;
        }
        self.context()
            .correlation
            .get("trace_id")
            .and_then(Value::as_str)
            .map(str::to_owned)
    }
}
