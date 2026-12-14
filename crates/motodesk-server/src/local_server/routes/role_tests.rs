//! What the screens keep for an administrator, the service refuses to anyone else.

use axum::body::Body;
use axum::http::{header, Request};
use axum::Router;
use tower::ServiceExt;

use crate::local_server::local_accounts::{create_account, login, setup, NewAccount};
use crate::local_server::local_auth::LOCAL_TOKEN_HEADER;
use crate::local_server::loopback_api;
use crate::local_server::state::SharedState;
use crate::local_server::test_support::{execute, shop};

const PASSWORD: &str = "mot de passe";

/// In an order an administrator can go through: the category renamed before it is removed.
const FOR_ADMINISTRATORS: &[(&str, &str, &str)] = &[
    ("POST", "/api/import/preview", "{}"),
    ("POST", "/api/import/commit", "{}"),
    ("POST", "/api/vehicle-categories", r#"{"label":"Quad","icon":"tractor"}"#),
    ("PATCH", "/api/vehicle-categories/moto", r#"{"label":"Motos","icon":"motorbike"}"#),
    ("DELETE", "/api/vehicle-categories/moto", ""),
    ("PUT", "/mesh/static-peers", r#"{"peers":["192.168.1.42:17301"]}"#),
    ("POST", "/api/sync/retry-refused", ""),
    ("POST", "/api/sync/restore-gap/dismiss", ""),
    ("GET", "/api/network/access-changes", ""),
    ("POST", "/api/network/access-changes/seen", r#"{"ids":[]}"#),
];

/// Asks the cloud for everything when it is let through, so only refusals are tried.
const RESYNC: (&str, &str, &str) = ("POST", "/api/sync/force-resync", "");

async fn status(api: &Router, state: &SharedState, (method, path, body): (&str, &str, &str)) -> u16 {
    let request = Request::builder()
        .method(method)
        .uri(path)
        .header(LOCAL_TOKEN_HEADER, state.local_token.as_str())
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    api.clone().oneshot(request).await.unwrap().status().as_u16()
}

#[tokio::test]
async fn what_is_an_administrators_to_do_is_refused_to_an_employee_and_to_nobody() {
    let state = shop().await;
    setup(&state, "camille", PASSWORD, PASSWORD).await.unwrap();
    let lea = NewAccount { username: "lea".into(), password: PASSWORD.into(), confirm: PASSWORD.into(), role: "employee".into(), full_name: None };
    create_account(&state, lea).await.unwrap();
    let api = loopback_api(state.clone());
    let every = FOR_ADMINISTRATORS.iter().copied().chain([RESYNC]);

    login(&state, "lea", PASSWORD).await.unwrap();
    for route in every.clone() {
        assert_eq!(status(&api, &state, route).await, 403, "an employee: {} {}", route.0, route.1);
    }
    // What an employee needs to do their work stays open to them.
    assert_eq!(status(&api, &state, ("GET", "/api/vehicle-categories", "")).await, 200);

    execute(&state, "DELETE FROM cached_session").await;
    for route in every {
        assert_eq!(status(&api, &state, route).await, 401, "nobody: {} {}", route.0, route.1);
    }

    login(&state, "camille", PASSWORD).await.unwrap();
    for &route in FOR_ADMINISTRATORS {
        let answer = status(&api, &state, route).await;
        assert!(answer != 401 && answer != 403, "an administrator: {} {} answered {answer}", route.0, route.1);
    }
}
