//! Online accounts.

use axum::http::Method;
use serde::Serialize;

use crate::error::ApiResult;
use crate::session::Client;
use crate::sync::BootstrapResult;
use crate::types::{PublicUser, TokenBundle};

#[derive(Debug, Clone, Serialize)]
pub struct RegisterPayload {
    pub email: String,
    pub password: String,
    pub full_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub company_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub invite_code: Option<String>,
}

/// Hand the session to the local server, which keeps it for offline `/me` and for its own
/// cloud sync. Best effort: the local server may still be starting.
///
/// A session of a local network is never handed over: it is the service's own record, and
/// sending it back replaces that record with one the service no longer recognises, which
/// signs the user out.
pub async fn sync_session_to_local(client: &Client, bundle: &TokenBundle) {
    if bundle.user.is_local() {
        return;
    }
    let _ = client.call(Method::POST, "/api/auth/sync-session").public().json(bundle).done().await;
}

/// Hand a fresh sign-in to the local server. Unlike the quiet one above, this one can refuse:
/// an account from another company than this PC's data must not sign in, and the cloud session
/// it just opened is closed again rather than left half-open.
async fn adopt_sign_in(client: &Client, bundle: &TokenBundle) -> ApiResult<()> {
    match client.call(Method::POST, "/api/auth/sync-session").public().json(bundle).done().await {
        Err(e) if e.code == "company_mismatch" => {
            client.cloud().logout(&bundle.refresh_token).await;
            client.set_tokens(None);
            Err(e)
        }
        // Anything else: the local server may still be starting.
        _ => Ok(()),
    }
}

/// Import shop data from the cloud into the local database (first run, or an empty one).
pub async fn bootstrap_from_cloud(client: &Client) -> Option<BootstrapResult> {
    client.call(Method::POST, "/api/sync/bootstrap-from-cloud").public().send().await.ok()
}

pub async fn login(client: &Client, identifier: &str, password: &str) -> ApiResult<TokenBundle> {
    let bundle = client.cloud().login(identifier, password).await?;
    client.set_tokens(Some(bundle.clone()));
    adopt_sign_in(client, &bundle).await?;
    Ok(bundle)
}

pub async fn register(client: &Client, payload: &RegisterPayload) -> ApiResult<TokenBundle> {
    let bundle = client.cloud().register(payload).await?;
    client.set_tokens(Some(bundle.clone()));
    adopt_sign_in(client, &bundle).await?;
    Ok(bundle)
}

/// Sign out of the cloud (when there is one) and of this PC.
pub async fn logout(client: &Client) {
    if let Some(tokens) = client.tokens() {
        if !tokens.refresh_token.is_empty() && !tokens.user.is_local() {
            client.cloud().logout(&tokens.refresh_token).await;
        }
    }
    client.set_tokens(None);
    let _ = client.call(Method::POST, "/api/auth/logout").public().done().await;
}

/// Who the local server says is signed in on this PC.
pub async fn local_me(client: &Client) -> ApiResult<PublicUser> {
    client.call(Method::GET, "/api/auth/me").public().send().await
}

// ---- the session of the previous run ---------------------------------------------------------

/// Find the session of the previous run, if it still stands.
///
/// What is kept between two runs is a plain file anyone at this PC can write, so it is never
/// taken at its word: the cloud confirms it, or the service holds the same session itself.
pub async fn restore(client: &Client) -> Option<PublicUser> {
    let cached = client.hydrate()?;
    if cached.user.is_local() {
        // A local session is the service's own record: there is no cloud to ask.
        return match local_me(client).await {
            Ok(me) if me.is_local() => Some(me),
            _ => {
                client.set_tokens(None);
                None
            }
        };
    }
    if cached.access_token.is_empty() {
        return None;
    }
    match client.cloud().me(&cached.access_token).await {
        Ok(fresh) => {
            let promoted = cached.user.role != fresh.role && fresh.role == "admin";
            let mut bundle = TokenBundle { user: fresh, ..cached.clone() };
            // Promoted to admin since the token was issued: a new token carries the role.
            if promoted && !cached.refresh_token.is_empty() {
                if let Ok(renewed) = client.cloud().refresh(&cached.refresh_token).await {
                    bundle = renewed;
                }
            }
            client.set_tokens(Some(bundle.clone()));
            sync_session_to_local(client, &bundle).await;
            Some(bundle.user)
        }
        // An expired access token is renewed, not signed out.
        Err(e) if e.is_unauthorized() => match client.refresh_session().await {
            Some(bundle) => {
                sync_session_to_local(client, &bundle).await;
                Some(bundle.user)
            }
            None if client.tokens().is_none() => None,
            // The cloud could not be reached to renew.
            None => held_by_service(client, &cached.user).await,
        },
        // Offline.
        Err(_) => held_by_service(client, &cached.user).await,
    }
}

/// The session when the cloud cannot be asked: the one the service holds for the same account,
/// with the name and the role the service has for it.
async fn held_by_service(client: &Client, claimed: &PublicUser) -> Option<PublicUser> {
    match local_me(client).await {
        // A local network's session is never reached through a file that says it is online.
        Ok(held) if held.id == claimed.id && !held.is_local() => Some(held),
        _ => {
            client.set_tokens(None);
            None
        }
    }
}
