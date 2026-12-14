pub mod access_changes;
pub mod assistant;
pub mod auth_guard;
pub mod backup;
pub mod backup_copy;
pub mod backup_format;
pub mod bootstrap;
pub mod cloud;
pub mod company;
pub mod credit;
pub mod db;
pub mod error;
pub mod fiscal;
pub mod local_accounts;
pub mod local_auth;
pub mod mesh;
pub mod recovery;
pub mod recovery_key;
pub mod mesh_auth;
pub mod network_devices;
pub mod pos;
pub mod routes;
pub mod secrets;
pub mod shared_folder;
pub mod state;
pub mod supervised;
pub mod sync_engine;
pub mod sync_log;
pub mod validate;
#[cfg(any(test, feature = "test-support"))]
pub mod test_support;

use std::sync::Arc;

use axum::Router;
use tower_http::catch_panic::CatchPanicLayer;
use tower_http::limit::RequestBodyLimitLayer;
use tracing::info;

use crate::local_server::state::LocalState;

/// Loopback business API (must match desktop/src/lib/api/localApi.ts).
pub const LOCAL_API_PORT: u16 = 17300;
pub const LOCAL_API_URL: &str = "http://127.0.0.1:17300";
/// LAN mesh listener — only `/mesh/apply` is mounted here.
pub const MESH_API_PORT: u16 = 17301;

/// A listening socket that a program started by this one does not inherit.
///
/// When Motodesk restarts itself (after a restore, say) the new process is a child of the old
/// one and, on Windows, receives every inheritable handle. A listening socket is one: the new
/// process then held port 17300 itself, for as long as it ran, and could never bind it.
fn bind_listener(addr: &str) -> std::io::Result<tokio::net::TcpListener> {
    use socket2::{Domain, Protocol, Socket, Type};

    let addr: std::net::SocketAddr = addr
        .parse()
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e))?;
    let socket = Socket::new(Domain::for_address(addr), Type::STREAM, Some(Protocol::TCP))?;
    #[cfg(windows)]
    socket.set_no_inherit(true)?;
    // No SO_REUSEADDR: on Windows it would let a second program share the port.
    socket.bind(&addr.into())?;
    socket.listen(1024)?;
    socket.set_nonblocking(true)?;
    tokio::net::TcpListener::from_std(socket.into())
}

/// How long a starting Motodesk waits for the previous one to let go of its ports.
const PORT_WAIT: std::time::Duration = std::time::Duration::from_secs(20);

/// Bind a listener, trying again while the previous Motodesk is still closing. A restart (after
/// a restore, say) launches the new process before the old one has exited, and both want the
/// same ports; failing on the first refusal left the new one without a data service.
async fn bind_when_free(addr: &str, port: u16) -> Result<tokio::net::TcpListener, crate::startup::StartupError> {
    bind_within(addr, port, PORT_WAIT).await
}

async fn bind_within(
    addr: &str,
    port: u16,
    wait: std::time::Duration,
) -> Result<tokio::net::TcpListener, crate::startup::StartupError> {
    let deadline = tokio::time::Instant::now() + wait;
    loop {
        match bind_listener(addr) {
            Ok(listener) => return Ok(listener),
            Err(source) if tokio::time::Instant::now() >= deadline => {
                return Err(crate::startup::StartupError::PortInUse { port, source })
            }
            Err(_) => tokio::time::sleep(std::time::Duration::from_millis(250)).await,
        }
    }
}

/// What every route of the service sits behind, whoever calls it.
///
/// A handler that crashes answers like any other failure. Left to climb, the crash would take
/// with it whatever was to bring the answer back, and the screen waiting for it would wait for ever.
fn guarded<S: Clone + Send + Sync + 'static>(routes: Router<S>) -> Router<S> {
    routes
        .layer(CatchPanicLayer::custom(error::crashed))
        .layer(RequestBodyLimitLayer::new(16 * 1024 * 1024))
}

/// The loopback business API over `state`: what listens on 127.0.0.1, without the socket.
pub fn loopback_api(state: state::SharedState) -> Router {
    guarded(
        Router::new()
            .merge(routes::health::router())
            .merge(routes::business_router(state.clone())),
    )
    .layer(local_auth::cors_layer())
    .with_state(state)
}

/// A running data service: its state, and the loopback API as a value.
///
/// A host that lives in the same process (the GPUI interface) calls `api` directly instead of
/// going through the socket; the Tauri webview keeps using the socket.
pub struct Started {
    pub state: state::SharedState,
    pub api: Router,
}

/// Start the data service. `default_data_dir` is where this host keeps the app's data
/// (`%APPDATA%\com.motodesk.app` on Windows).
pub async fn start(default_data_dir: std::path::PathBuf, local_token: String) -> anyhow::Result<Started> {
    // Before touching the database: the previous process may still have it open, and a restore
    // waiting to be applied must not be applied under it. Its ports are the sign it has left.
    drop(bind_when_free(&format!("127.0.0.1:{LOCAL_API_PORT}"), LOCAL_API_PORT).await?);

    let data_dir = crate::previous_install::data_dir_in_use(default_data_dir);
    std::fs::create_dir_all(&data_dir)?;
    // A restore that cannot be applied must not stop the app from starting on its
    // current data: the failure is logged and said, and the restore stays queued. Unless that data
    // could not be put back in its place: going on would open an empty shop.
    if let Err(e) = backup::apply_pending_restore(&data_dir) {
        if e.is::<crate::startup::StartupError>() {
            return Err(e);
        }
        tracing::error!(error = %format!("{e:#}"), "could not apply the pending restore; starting on the current data");
        backup::warn_restore_not_applied(&data_dir);
    }
    let db_path = data_dir.join("local.db");

    let pool = db::init_pool(&db_path).await?;
    db::migrate_safely(&pool, &data_dir).await?;
    db::ensure_device_id(&pool).await?;
    backup::finish_restore(&pool, &data_dir).await?;
    let cloud_url = db::ensure_cloud_url(&pool).await?;
    if local_accounts::repair_half_joined(&pool).await? {
        tracing::warn!("a join that stopped halfway was undone: this PC can create or join a network again");
        let _ = secrets::clear_mesh_secret();
    }
    let mesh_secret = db::current_mesh_secret(&pool).await?;
    if let Some(ref secret) = mesh_secret {
        // Move a database copy into the keychain, and only forget the
        // database copy once the keychain has demonstrably kept it.
        match secrets::store_mesh_secret(secret) {
            Ok(()) => {
                let _ = sqlx::query("UPDATE sync_state SET mesh_secret = NULL WHERE id = 1")
                    .execute(&pool)
                    .await;
            }
            Err(e) => {
                tracing::warn!(error = %e, "OS keychain unavailable; mesh secret stays in the local database");
            }
        }
    }
    let company_id = db::load_company_id(&pool).await?;

    let state = Arc::new(LocalState::new(
        pool,
        data_dir.clone(),
        cloud_url,
        mesh_secret,
        company_id,
        local_token,
    ));

    // The background mode follows the owner's choice, or the PC's role in the network.
    routes::background::refresh(&state).await;

    let loopback = loopback_api(state.clone());

    let loopback_addr = format!("127.0.0.1:{LOCAL_API_PORT}");
    let loopback_listener = bind_when_free(&loopback_addr, LOCAL_API_PORT).await?;
    state
        .local_port
        .store(LOCAL_API_PORT, std::sync::atomic::Ordering::Relaxed);

    let mesh_router = guarded(routes::mesh::lan_router()).with_state(state.clone());
    let mesh_addr = format!("0.0.0.0:{MESH_API_PORT}");
    let mesh_listener = bind_when_free(&mesh_addr, MESH_API_PORT).await?;
    state
        .mesh_port
        .store(MESH_API_PORT, std::sync::atomic::Ordering::Relaxed);
    let _ = sqlx::query("UPDATE sync_state SET local_port = $1 WHERE id = 1")
        .bind(MESH_API_PORT as i32)
        .execute(&state.db)
        .await;

    if let Err(e) = fiscal::announce_unsent(&state).await {
        tracing::warn!(error = %e, "could not queue unsent journal entries");
    }
    mesh::start_discovery(state.clone(), MESH_API_PORT);
    sync_engine::spawn(state.clone());
    backup::spawn_auto(state.clone());

    let loopback_state = state.clone();
    let api = loopback.clone();
    tokio::spawn(async move {
        if let Err(e) = axum::serve(loopback_listener, loopback).await {
            tracing::error!(error = %e, "local business API crashed");
        }
        let _ = loopback_state;
    });
    tokio::spawn(async move {
        if let Err(e) = axum::serve(mesh_listener, mesh_router).await {
            tracing::error!(error = %e, "mesh API crashed");
        }
    });

    info!(base_url = %LOCAL_API_URL, mesh_port = MESH_API_PORT, "local API listening");

    let boot_state = state.clone();
    tokio::spawn(async move {
        if let Err(e) = bootstrap::bootstrap_from_cloud(&boot_state).await {
            tracing::warn!(error = %e, "startup cloud bootstrap failed");
        }
    });

    Ok(Started { state, api })
}

#[derive(Clone, serde::Serialize)]
pub struct LocalApiInfo {
    pub url: String,
    pub token: String,
}

#[cfg(test)]
mod crash_tests {
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use axum::routing::get;
    use tower::ServiceExt;

    use super::*;

    async fn broken() -> &'static str {
        panic!("on purpose, for the test")
    }

    /// Called in-process, as the screens call it: the crash comes back as an answer, and the
    /// service goes on answering.
    #[tokio::test]
    async fn a_handler_that_crashes_answers_in_words() {
        let api: Router = guarded(Router::new().route("/broken", get(broken)).route("/fine", get(|| async { "ok" })));
        let ask = |path: &'static str| api.clone().oneshot(Request::get(path).body(Body::empty()).unwrap());

        let answer = ask("/broken").await.unwrap();
        assert_eq!(answer.status(), StatusCode::INTERNAL_SERVER_ERROR);
        let body = axum::body::to_bytes(answer.into_body(), 64 * 1024).await.unwrap();
        let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(body["error"]["code"], "internal_error");
        let said = body["error"]["message"].as_str().unwrap();
        assert!(said.starts_with("Une erreur inattendue") && !said.contains("on purpose"), "{said}");

        assert_eq!(ask("/fine").await.unwrap().status(), StatusCode::OK);
    }
}

#[cfg(test)]
mod port_tests {
    use super::*;
    use std::time::Duration;

    #[tokio::test]
    async fn a_port_the_previous_process_is_about_to_release_is_waited_for() {
        let held = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = held.local_addr().unwrap().to_string();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(600)).await;
            drop(held);
        });
        let started = std::time::Instant::now();
        let listener = bind_within(&addr, 0, Duration::from_secs(10)).await.expect("bound once it was free");
        assert!(started.elapsed() >= Duration::from_millis(400), "it did wait");
        drop(listener);
    }

    #[tokio::test]
    async fn a_port_that_stays_taken_is_reported_after_the_wait() {
        let held = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = held.local_addr().unwrap().to_string();
        let err = bind_within(&addr, 4242, Duration::from_millis(500)).await.unwrap_err();
        assert!(matches!(err, crate::startup::StartupError::PortInUse { port: 4242, .. }));
        drop(held);
    }
}
