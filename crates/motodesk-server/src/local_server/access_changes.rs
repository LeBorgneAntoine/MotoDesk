//! Who can administer the shop, as changed by another PC.
//!
//! The PCs of a network copy each other's accounts and recovery key, the newest winning, without
//! knowing who made a change: a database edited by hand on one PC spreads like any other. So a PC
//! that receives a change to who can administer writes it down, and tells its administrators
//! until one of them says it was seen. Nothing is refused: it is a warning, not a lock.
//!
//! The record is this PC's own, in the audit trail: it is not replicated.

use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{Sqlite, SqlitePool, Transaction};
use uuid::Uuid;

use crate::local_server::error::LocalResult;
use crate::local_server::local_accounts::Account;

const RECEIVED: &str = "access_change_received";
const SEEN: &str = "access_change_seen";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// An account became an administrator, a new one or an existing one.
    AdminAdded,
    /// An administrator was demoted, disabled or deleted.
    AdminRemoved,
    /// An administrator's password (or username) is another one.
    AdminPassword,
    /// The network's recovery key is another one.
    RecoveryKey,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AccessChange {
    pub id: String,
    pub kind: Kind,
    /// The account's username; empty for the recovery key.
    pub name: String,
    /// When this PC received it.
    pub at: String,
}

fn administers(a: &Account) -> bool {
    a.is_active && a.deleted_at.is_none() && matches!(a.role.as_str(), "admin" | "staff")
}

/// What differs, between the accounts held before and after, in who can administer.
pub(crate) fn between<'a>(before: &'a [Account], after: &'a [Account]) -> Vec<(Kind, &'a Account)> {
    after
        .iter()
        .filter_map(|now| {
            let was = before.iter().find(|a| a.id == now.id);
            match (was.filter(|a| administers(a)), administers(now)) {
                (None, true) => Some((Kind::AdminAdded, now)),
                (Some(was), false) => Some((Kind::AdminRemoved, was)),
                (Some(was), true) => {
                    let same = was.username == now.username
                        && was.password_hash == now.password_hash
                        && was.kdf_salt == now.kdf_salt
                        && was.srp_verifier == now.srp_verifier;
                    (!same).then_some((Kind::AdminPassword, was))
                }
                (None, false) => None,
            }
        })
        .collect()
}

pub(crate) async fn record(
    tx: &mut Transaction<'_, Sqlite>,
    kind: Kind,
    account_id: Option<&str>,
    name: &str,
) -> LocalResult<()> {
    sqlx::query(
        "INSERT INTO audit_log (id, action, entity_type, entity_id, payload, created_at)
         VALUES ($1, $2, $3, $4, $5, $6)",
    )
    .bind(Uuid::new_v4().to_string())
    .bind(RECEIVED)
    .bind(if kind == Kind::RecoveryKey { "network_recovery" } else { "local_account" })
    .bind(account_id)
    .bind(json!({ "kind": kind, "name": name }).to_string())
    .bind(Utc::now().to_rfc3339())
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// The changes no administrator of this PC has seen yet, the oldest first.
pub async fn pending(db: &SqlitePool) -> LocalResult<Vec<AccessChange>> {
    let rows: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT id, payload, created_at FROM audit_log AS received
          WHERE action = $1
            AND NOT EXISTS (SELECT 1 FROM audit_log WHERE action = $2 AND entity_id = received.id)
          ORDER BY created_at, rowid",
    )
    .bind(RECEIVED)
    .bind(SEEN)
    .fetch_all(db)
    .await?;
    #[derive(Deserialize)]
    struct Payload {
        kind: Kind,
        name: String,
    }
    Ok(rows
        .into_iter()
        .filter_map(|(id, payload, at)| {
            let Payload { kind, name } = serde_json::from_str(&payload).ok()?;
            Some(AccessChange { id, kind, name, at })
        })
        .collect())
}

/// An administrator says they have seen these.
pub async fn acknowledge(db: &SqlitePool, actor_id: &str, ids: &[String]) -> LocalResult<()> {
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
    for id in ids {
        sqlx::query(
            "INSERT INTO audit_log (id, actor_id, action, entity_type, entity_id, payload, created_at)
             VALUES ($1, $2, $3, 'access_change', $4, '{}', $5)",
        )
        .bind(Uuid::new_v4().to_string())
        .bind(actor_id)
        .bind(SEEN)
        .bind(id)
        .bind(Utc::now().to_rfc3339())
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(())
}

/// When this PC last received a change that can keep an administrator from signing in, if none
/// has seen it: what the sign-in screen warns about. No name, as anyone can read that screen.
pub async fn unseen_lockout(db: &SqlitePool) -> LocalResult<Option<String>> {
    Ok(pending(db)
        .await?
        .into_iter()
        .filter(|change| matches!(change.kind, Kind::AdminPassword | Kind::AdminRemoved))
        .map(|change| change.at)
        .max())
}
