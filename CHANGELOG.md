# Changelog

## [Unreleased]

## [1.3.7] - 2026-12-30

- Guard remaining non-blocking `try_lock()` tests in `tests/probes.rs` and ignore `queue_pressure` summaries in `smoke/panic-profiles` `before_send` hook counting.

## [1.3.6] - 2026-12-30

- Sync `fuzz/` and `smoke/` Cargo manifests and lockfiles to `1.3.6`.

## [1.3.5] - 2026-12-30

- Guard `tests/probes.rs` against non-blocking `try_lock()` contention during background sender startup on Windows CI.

## [1.3.4] - 2026-12-30

- Format `tests/frameworks.rs` with `rustfmt` so SDK qualification passes.

## [1.3.3] - 2026-12-30

- Actix-web middleware: route 4xx `Err(error)` responses through `scope.headers(status, None)` instead of emitting `backend_exception`, while preserving 5xx `backend_exception` capture.

## [1.3.2] - 2026-12-25

- Fix background flush contention in `tower::tests::tower_defers_header_map_allocation_on_200_ok_and_materializes_when_captured` by batching test events until explicit `flush_async`.

## [1.3.1] - 2026-12-25

- Eliminate intermediate string allocations and combine provider token regex scanning in `Privacy::scrub` and `Privacy::sensitive_key` so ordinary capture stays well within caller allocation and latency budgets.

## [1.3.0] - 2026-12-25

- Expand telemetry privacy redaction to cover acronym keys, database/broker connection strings, provider tokens, Slack/Discord webhook URLs, PEM private keys, SSNs, `_debug_probe` parameters, percent-encoded pairs, and padded JSON strings aligned with the shared privacy conformance corpus.
- Add `Config::propagate_response_trace_header` (default `false`) so outgoing HTTP responses include `X-DebugBundle-Trace-Id` only when the incoming request carried one or when explicitly opted in, and materialize/protect request headers lazily on capture in Tower/Axum and Actix Web middleware.

## [1.2.0] - 2026-12-13

- Add server-side security decisions with an identity-free mode. Redact security source secrets and reference keys in telemetry.
- Require serde_json 1.0.157 or later to include the upstream JSON validation fixes.

## [1.1.1] - 2026-11-25

- Apply exact-key privacy to captured events and relayed browser evidence while preserving validated protocol fields.
- Require patched `url` and `actix-http` versions for the relevant SDK features. The 1.1.0 candidate stopped at the dependency audit.
- Avoid cloning protected sections that the event boundary rebuilds to stay within the existing capture allocation budget.

## [1.0.2] - 2026-11-15

- Withhold hook replacements that exceed bounded JSON validation before optional-field reduction. Unvalidated malformed evidence cannot be silently repaired or restore pre-hook content.

- Select the current package's exact archive for native preparation when older local candidates are retained.
- Preserve invalid-return fallback when optional evidence is both malformed and oversized; cover mixed evidence fields with the shared hook-budget corpus.

## [1.0.1] - 2026-11-15

- Align installation, initialization, integrations, first-event verification and configuration documentation with the shared SDK pattern. Keep credentials, delivery modes and runtime lifecycle requirements explicit.
- Runtime APIs and capture behavior are unchanged; this patch updates distributed documentation and package version metadata.


## [1.0.0] — 2026-11-14

Initial stable Rust SDK: bounded primitive capture, mandatory privacy, typed
exception evidence, strict indexed delivery, private local arrays, revocable
operation/task context, probes, authenticated configuration, signed triggers,
opt-in recovery, composable tracing/log adapters and explicit panic observation.

Axum/Tower and Actix Web integrations preserve native service/future/body
behaviour. Browser relay factories provide protected canonical ingress, origin
validation, bounded uploads, local/forwarded delivery and an authenticated durable
spool with per-index ACK progress. A client-owned shared limiter interface supports
replica-aware application stores.
Known relay acknowledgements retain their bounded record/file lease through
callback pressure and persistence failures. Exact progress/completion retries are
idempotent after lost callback results; shutdown remains finite.

Private storage has descriptor-relative Unix operations and a narrow Windows
Win32 boundary with private DACLs, pinned ancestors and reparse refusal. Windows
source cross-compiles under Rust 1.89. Native acceptance is recorded per exact
candidate; cross-compilation alone does not establish runtime/coverage safety.
Composed snapshots preserve causes/aggregate children, unsafe limitations and
honest UTF-8/graph truncation. Full queues skip lazy producers even while native
HTTP is stalled and the callback lane is free.
Snapshot composition reserves the serialized evidence field wrapper inside the
shared 32 KiB budget, including escaped control-character-heavy frame data.
Combined evidence limits reduce optional metadata before discarding a valid
primary or restoring content removed by an owner hook. Receive validation stays
strict; malformed bounded replacements retain their existing fallback behaviour.

Candidate archives retain only the approved source, fixtures and documentation;
local dependencies and hidden metadata are excluded and rejected before extraction.

Local Linux qualification includes exact-crate consumers, real Core ingestion and
local CLI processing, published Browser-to-both-Rust-relay checks, per-file line
coverage, bounded sanitizer fuzzing and measured resource/cost regression budgets.
The baseline candidate passed Linux x64/arm64, native macOS/Windows and extracted-
artifact qualification. The deep audit adds full nested snapshot graph remapping,
bounded public privacy-key matching, explicit Rustls and disabled automatic
response decompression even when an application enables reqwest compression.
Real certificate-chain, hostname, expiry, redirect and stalled-handshake tests
plus a feature-unified gzip regression run with the packaged test suite.
Rejected or capacity-exhausted configuration now disposes application hooks,
transports and limiter stores through separate unwind boundaries, preventing an
initialization failure from escaping or double-panicking across SDK fields.
Synchronous bootstrap limits remain explicit; admitted-client cleanup is deferred.
Disabled native logging without an application sink returns before the record-
building frame and recursion guard. Application tee filtering, callbacks and flush
remain active when SDK capture is disabled or detached. Existing performance
budgets and benchmark samples remain unchanged.
Rejected recursive calls preserve the outer guard for native log/tracing
adapters and panic observation, including repeated application-bridge attempts.
Every release requires fresh exact-source and exact-artifact qualification.
Version-tag publishing derives the qualified archive automatically and uses
crates.io Trusted Publishing, followed by genuine registry-installed standalone,
Axum and Actix applications. Current packaged documentation includes registry
installation instructions for the stable version.

## [1.0.0-alpha.1] — 2026-11-13

Initial prerelease of the audited SDK. The stable release retains its runtime
behaviour and incorporates release automation and package-documentation corrections.
