//! Shell++ sync server (docs/sync-protocol.md; docs/architecture.md,
//! section 10.2). AGPL-3.0-only. It stores accounts, encrypted record
//! envelopes and key wraps and never sees a password, a key or a record's
//! plaintext (principle 5).

#![forbid(unsafe_code)]

pub mod accounts;
pub mod admin;
pub mod api;
pub mod config;
pub mod db;
pub mod error;
mod metrics;
pub mod migrate;
pub mod model;
pub mod ratelimit;
pub mod records;
pub mod secrets;
pub mod state;

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use tokio::net::TcpListener;

pub use config::Config;
pub use db::Db;
pub use state::Shared;

/// Why the server did not start.
#[derive(Debug, thiserror::Error)]
pub enum StartError {
    #[error("{0}")]
    Config(#[from] config::ConfigError),
    #[error("database: {0}")]
    Db(#[from] db::DbError),
    #[error(
        "the database schema is version {found}; run `shellpp-server migrate` (needs {needed})"
    )]
    OldSchema { found: i64, needed: i64 },
    #[error("cannot listen: {0}")]
    Listen(std::io::Error),
    #[error(
        "the server secret opens none of the TOTP secrets in this database: is it the secret \
         this database was made with? (server README, \"Update\"); to go on with a new secret, \
         reset TOTP of each account first with `admin user reset-totp`"
    )]
    WrongSecret,
}

/// Refuses a server secret that opens none of the TOTP secrets at rest of
/// this database (D177): started with another secret, the server would
/// answer every sign-in with TOTP with an error and change the fake salts.
/// A few rows are tried; one that opens is enough (a damaged row elsewhere
/// does not stop the server). A database without TOTP secrets passes.
pub fn check_server_secret(db: &Db, keys: &secrets::ServerKeys) -> Result<(), StartError> {
    let rows = db.tx(db::TxKind::Read, |tx| {
        tx.query(
            "SELECT user_id, totp_secret_enc FROM users WHERE totp_secret_enc IS NOT NULL \
             ORDER BY user_id LIMIT 5",
            &[],
            &[db::Ty::Uuid, db::Ty::Bytes],
        )
    })?;
    let opens = |row: &Vec<db::Val>| match (row[0].uuid(), row[1].bytes()) {
        (Some(user_id), Some(blob)) => keys.open_totp(user_id, blob).is_some(),
        _ => false,
    };
    if rows.is_empty() || rows.iter().any(opens) {
        Ok(())
    } else {
        Err(StartError::WrongSecret)
    }
}

/// Opens the database and checks that its schema is current (`serve`
/// refuses an older one; `migrate` upgrades it).
pub fn open_checked(config: &Config) -> Result<Db, StartError> {
    let db = Db::open(&config.database_url)?;
    let found = migrate::version(&db)?;
    if found != migrate::CURRENT {
        return Err(StartError::OldSchema {
            found,
            needed: migrate::CURRENT,
        });
    }
    Ok(db)
}

/// A server listening on `listener`, with the daily purge.
pub async fn serve_on(
    listener: TcpListener,
    shared: Arc<Shared>,
    shutdown: impl std::future::Future<Output = ()> + Send + 'static,
) -> std::io::Result<()> {
    // Dropping a JoinHandle detaches the task. Cancel all the background
    // tasks even when the caller drops serve_on before graceful shutdown.
    let mut maintenance = tokio::task::JoinSet::new();
    let (_stop_metrics, stop_metrics) = tokio::sync::oneshot::channel::<()>();
    if let Some(port) = shared.config.metrics_port {
        let metrics = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, port.get())).await?;
        let router = metrics::router(&shared);
        maintenance.spawn(async move {
            if axum::serve(metrics, router)
                .with_graceful_shutdown(async move {
                    let _ = stop_metrics.await;
                })
                .await
                .is_err()
            {
                tracing::warn!("local metrics listener stopped");
            }
        });
    }
    maintenance.spawn(metrics::report(shared.db.metrics.clone()));
    let purge_state = shared.clone();
    maintenance.spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(24 * 60 * 60));
        loop {
            interval.tick().await;
            let days = purge_state.config.tombstone_retention_days;
            let result = purge_state
                .db
                .run(db::TxKind::Write, move |tx| {
                    accounts::purge(tx, days, model::now())
                })
                .await;
            match result {
                Ok(count) => tracing::info!(tombstones = count, "purge done"),
                Err(error) => tracing::warn!(code = error.code, "purge failed"),
            }
        }
    });
    let prune_state = shared.clone();
    maintenance.spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(10 * 60));
        loop {
            interval.tick().await;
            prune_state.limiters.prune();
        }
    });
    let app = api::router(shared).into_make_service_with_connect_info::<SocketAddr>();
    // Axum polls the signal in a separate task. Wake it on cancellation
    // too, so it releases the caller's future and drains open connections.
    let (_cancel, cancelled) = tokio::sync::oneshot::channel::<()>();
    let result = axum::serve(listener, app)
        .with_graceful_shutdown(async move {
            tokio::select! {
                _ = shutdown => {}
                _ = cancelled => {}
            }
        })
        .await;
    maintenance.shutdown().await;
    result
}

/// Binds `config.bind` and serves until `shutdown`.
pub async fn serve(
    config: Config,
    shutdown: impl std::future::Future<Output = ()> + Send + 'static,
) -> Result<(), StartError> {
    // On a blocking thread, as every database access of the server: the
    // synchronous PostgreSQL client starts a runtime of its own, which
    // panics on a thread that drives this one (found by the backup recipe
    // test of run 9: `serve` on PostgreSQL never started).
    let checked = config.clone();
    let db = tokio::task::spawn_blocking(move || {
        let db = open_checked(&checked)?;
        check_server_secret(&db, &secrets::ServerKeys::derive(&checked.server_secret))?;
        Ok::<_, StartError>(db)
    })
    .await
    .map_err(|_| StartError::Db(db::DbError::Failed("startup task failed".to_owned())))??;
    let listener = TcpListener::bind(config.bind)
        .await
        .map_err(StartError::Listen)?;
    tracing::info!(bind = %config.bind, "listening");
    let shared = Shared::new(db, config);
    serve_on(listener, shared, shutdown)
        .await
        .map_err(StartError::Listen)
}
