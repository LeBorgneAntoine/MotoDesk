//! The connection a statement typed in the SQL console runs on.
//!
//! A check made on the text, or on what a second parser makes of it, can be led astray by the way
//! a statement is written: layout, aliases, comments. So the connection itself holds the rules:
//!
//! - SQLite asks an authorizer about what a statement really does while compiling it;
//! - the secret columns are emptied before a read runs, in a transaction never committed. There
//!   is then nothing to find, whatever name, expression or join the statement goes through.

use std::ffi::{c_char, c_int, c_void, CStr};

use libsqlite3_sys as ffi;
use sqlx::pool::PoolConnection;
use sqlx::{Sqlite, SqlitePool};

use super::{console_may_write, sql_words, SECRET_TABLES};
use crate::local_server::error::{LocalError, LocalResult};

/// The one table the console may read that has secret columns, and those columns.
pub(super) const BLANKED_TABLE: &str = "sync_state";
pub(super) const BLANKED_COLUMNS: &[&str] = &["mesh_secret", "mesh_psk"];

#[derive(Clone, Copy)]
pub(super) enum Access {
    /// Any table but the secret ones, with the secret columns empty.
    Read,
    /// The same reads, and writes to the tables the console may write.
    Write,
}

/// A connection of its own for running `sql`, held to what `access` allows. Close it as soon as
/// the statement has run: a read of the secrets' table holds the database's write lock.
pub(super) async fn connect(
    pool: &SqlitePool,
    access: Access,
    sql: &str,
) -> LocalResult<PoolConnection<Sqlite>> {
    let mut conn = pool.acquire().await?;
    // The authorizer and the emptied columns stay with the connection, so it must never serve
    // anything else, even if the request is dropped half way. Closing it undoes the transaction.
    conn.close_on_drop();
    // A statement cannot read a table without naming it. A write that names this one has been
    // refused before reaching here.
    if matches!(access, Access::Read) && sql_words(sql).iter().any(|w| w == BLANKED_TABLE) {
        let emptied: Vec<String> = BLANKED_COLUMNS.iter().map(|c| format!("{c} = NULL")).collect();
        let blank = format!("UPDATE {BLANKED_TABLE} SET {}", emptied.join(", "));
        sqlx::query("BEGIN IMMEDIATE").execute(&mut *conn).await?;
        sqlx::query(&blank).execute(&mut *conn).await?;
    }
    let authorizer = match access {
        Access::Read => authorize::<false>,
        Access::Write => authorize::<true>,
    };
    let code = {
        let mut handle = conn.lock_handle().await?;
        // SAFETY: the handle is locked, and the callback is a plain function that takes no data.
        unsafe {
            ffi::sqlite3_set_authorizer(
                handle.as_raw_handle().as_ptr(),
                Some(authorizer),
                std::ptr::null_mut(),
            )
        }
    };
    if code != ffi::SQLITE_OK {
        return Err(LocalError::Internal(anyhow::anyhow!(
            "sqlite3_set_authorizer failed with code {code}"
        )));
    }
    Ok(conn)
}

/// A statement SQLite would not compile for the console is a refusal, not a failure.
pub(super) fn refusal(err: sqlx::Error) -> LocalError {
    let denied = err
        .as_database_error()
        .and_then(|db| db.code())
        .is_some_and(|code| code == ffi::SQLITE_AUTH.to_string());
    if denied {
        return LocalError::BadRequest(
            "La console ne permet pas cette instruction : elle touche à des données qu'elle ne peut pas lire ou modifier.".into(),
        );
    }
    err.into()
}

/// SQLite's question: may the statement being compiled do this? For a read or a write, `table` is
/// the table concerned.
unsafe extern "C" fn authorize<const WRITES: bool>(
    _data: *mut c_void,
    action: c_int,
    table: *const c_char,
    _column: *const c_char,
    _database: *const c_char,
    _trigger: *const c_char,
) -> c_int {
    let table = match table.is_null() {
        true => Some(""),
        // SAFETY: SQLite passes null or a NUL-terminated string that outlives the call.
        false => unsafe { CStr::from_ptr(table) }.to_str().ok(),
    };
    match table {
        Some(table) => verdict(WRITES, action, table),
        None => ffi::SQLITE_DENY,
    }
}

fn verdict(writes: bool, action: c_int, table: &str) -> c_int {
    let secret = || SECRET_TABLES.iter().any(|t| t.eq_ignore_ascii_case(table));
    match action {
        ffi::SQLITE_SELECT | ffi::SQLITE_FUNCTION | ffi::SQLITE_RECURSIVE => ffi::SQLITE_OK,
        ffi::SQLITE_READ if !secret() => ffi::SQLITE_OK,
        ffi::SQLITE_INSERT | ffi::SQLITE_UPDATE | ffi::SQLITE_DELETE
            if writes && console_may_write(table) =>
        {
            ffi::SQLITE_OK
        }
        _ => ffi::SQLITE_DENY,
    }
}
