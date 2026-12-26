//! Process-local operational counters. No client-controlled names, labels,
//! paths, identities or database details reach the output.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Weak};

use axum::extract::{Request, State};
use axum::http::{StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::routing::get;

use crate::Shared;

#[derive(Default)]
pub(crate) struct Counter(AtomicU64);

impl Counter {
    pub fn increment(&self) {
        self.0.fetch_add(1, Ordering::Relaxed);
    }

    pub fn get(&self) -> u64 {
        self.0.load(Ordering::Relaxed)
    }
}

#[derive(Default)]
pub(crate) struct Counters {
    requests: Counter,
    limited: Counter,
    unavailable: Counter,
    server_errors: Counter,
    db_errors: Counter,
    pub queue_full: Counter,
    pub queue_timeout: Counter,
    pub push_full: Counter,
}

/// Response extension set only for server-side database errors.
#[derive(Clone, Copy)]
pub(crate) struct DbFailure;

pub(crate) async fn observe(
    State(shared): State<Arc<Shared>>,
    request: Request,
    next: Next,
) -> Response {
    let response = next.run(request).await;
    let counters = &shared.db.metrics;
    counters.requests.increment();
    match response.status() {
        StatusCode::TOO_MANY_REQUESTS => counters.limited.increment(),
        StatusCode::SERVICE_UNAVAILABLE => counters.unavailable.increment(),
        _ => {}
    }
    if response.status().is_server_error() {
        counters.server_errors.increment();
    }
    if response.extensions().get::<DbFailure>().is_some() {
        counters.db_errors.increment();
    }
    response
}

/// Report a burst at most once per minute, including when scraping is off.
pub(crate) async fn report(counters: Arc<Counters>) {
    let mut previous = [0; 5];
    loop {
        tokio::time::sleep(std::time::Duration::from_secs(60)).await;
        let current = [
            counters.limited.get(),
            counters.server_errors.get(),
            counters.db_errors.get(),
            counters.queue_full.get(),
            counters.queue_timeout.get(),
        ];
        if current != previous {
            let [limited, errors, database, full, expired] =
                std::array::from_fn(|i| current[i].wrapping_sub(previous[i]));
            tracing::warn!(
                http_429 = limited,
                http_5xx = errors,
                db_errors = database,
                db_queue_full = full,
                db_queue_timeouts = expired,
                "server activity in the last minute"
            );
            previous = current;
        }
    }
}

fn render(state: &Shared) -> String {
    use std::fmt::Write as _;
    let counts = &state.db.metrics;
    let (active, waiting) = state.db.load();
    let mut out = String::new();
    for (name, value) in [
        ("http_requests", counts.requests.get()),
        ("http_429", counts.limited.get()),
        ("http_503", counts.unavailable.get()),
        ("http_5xx", counts.server_errors.get()),
        ("db_errors", counts.db_errors.get()),
        ("db_queue_full", counts.queue_full.get()),
        ("db_queue_timeouts", counts.queue_timeout.get()),
        ("push_rejected", counts.push_full.get()),
    ] {
        writeln!(
            out,
            "# TYPE shellpp_{name}_total counter\nshellpp_{name}_total {value}"
        )
        .unwrap();
    }
    for (name, value) in [
        ("db_active", active),
        ("db_waiting", waiting),
        (
            "push_active",
            crate::state::MAX_PUSHES - state.push_slots.available_permits(),
        ),
        (
            "argon2_waiting",
            state.argon2_waiting.load(Ordering::Relaxed),
        ),
    ] {
        writeln!(out, "# TYPE shellpp_{name} gauge\nshellpp_{name} {value}").unwrap();
    }
    out
}

async fn scrape(State(state): State<Weak<Shared>>) -> Response {
    let Some(state) = state.upgrade() else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    (
        [
            (
                header::CONTENT_TYPE,
                "text/plain; version=0.0.4; charset=utf-8",
            ),
            (header::CACHE_CONTROL, "no-store"),
        ],
        render(&state),
    )
        .into_response()
}

// Keep this router off the sync API. Idle scrapes must not keep the DB alive.
pub(crate) fn router(state: &Arc<Shared>) -> axum::Router {
    axum::Router::new()
        .route("/metrics", get(scrape))
        .with_state(Arc::downgrade(state))
}
