//! Shared fixtures for the local-server tests.
//!
//! Fiscal behaviour is only meaningful against a shop that could legally issue
//! an invoice, so the fixture fills in the mandatory mentions rather than
//! leaving each test to discover that validation refuses an empty profile.

use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, Once};
use std::time::{Duration, Instant};

use chrono::{NaiveDate, Utc};
use serde_json::json;
use uuid::Uuid;

use crate::local_server::db;
use crate::local_server::fiscal::Register;
use crate::local_server::state::{LocalState, SharedState};

/// A `motodesk_<name>_<id>` folder in the system's temporary folder, removed once this value is
/// dropped: at once on Windows when no file in it is open, otherwise as the test program ends.
/// A test that fails keeps its folder, to look at what it left.
///
/// Declare it before whatever opens files in it, so that it is dropped after. A state keeps its
/// own (see [`state_in`]), since the server tasks that share a state outlive the test's variables.
pub struct TestDir(PathBuf);

impl TestDir {
    pub fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("motodesk_{name}_{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Deref for TestDir {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.0
    }
}

impl AsRef<Path> for TestDir {
    fn as_ref(&self) -> &Path {
        &self.0
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        if std::thread::panicking() {
            eprintln!("test folder kept: {}", self.0.display());
            return;
        }
        // Only Windows refuses to delete an open file. That matters: a test may keep a state's
        // database after the state, and elsewhere the files would go from under it.
        if cfg!(windows) {
            // A program with a failing test ends without running what was left for its end, so
            // the folders of the tests already over go as the others finish.
            if let Ok(mut waiting) = AT_EXIT.lock() {
                waiting.retain(|dir| !remove_within(dir, Duration::ZERO));
            }
            if remove_within(&self.0, Duration::from_millis(100)) {
                return;
            }
        }
        // Often on Windows too: a connection on its way back to the pool is held by a task of
        // the test's runtime, and stays open until that runtime is gone.
        remove_at_exit(self.0.clone());
    }
}

/// Remove a folder, retrying while a file in it is open: SQLite closes the connections of a
/// dropped pool on their own threads, a moment later, and Windows does not delete an open file.
fn remove_within(dir: &Path, patience: Duration) -> bool {
    let until = Instant::now() + patience;
    loop {
        match std::fs::remove_dir_all(dir) {
            Ok(()) => return true,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return true,
            Err(_) if Instant::now() >= until => return false,
            Err(_) => std::thread::sleep(Duration::from_millis(10)),
        }
    }
}

static AT_EXIT: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

/// Remove `dir` as the test program ends. The test harness has no hook for that; the C runtime
/// does, and runs it while the other threads can still close their files.
fn remove_at_exit(dir: PathBuf) {
    extern "C" {
        fn atexit(run: extern "C" fn()) -> std::os::raw::c_int;
    }
    extern "C" fn remove_left_over() {
        let Ok(dirs) = AT_EXIT.lock() else { return };
        for dir in dirs.iter() {
            remove_within(dir, Duration::from_secs(2));
        }
    }
    static REGISTER: Once = Once::new();
    // SAFETY: `atexit` is the C standard library's, and the function given does not unwind.
    REGISTER.call_once(|| unsafe {
        atexit(remove_left_over);
    });
    if let Ok(mut dirs) = AT_EXIT.lock() {
        dirs.push(dir);
    }
}

/// The state of a service whose files are in `dir`, which is removed with the state.
pub fn state_in(
    pool: sqlx::SqlitePool,
    dir: TestDir,
    mesh_secret: Option<String>,
    company_id: Option<Uuid>,
) -> LocalState {
    let mut state = LocalState::new(
        pool,
        dir.to_path_buf(),
        "http://127.0.0.1:8080".into(),
        mesh_secret,
        company_id,
        "test-local-token".into(),
    );
    state.test_dir = Some(dir);
    state
}

/// A database with a complete company profile and an empty journal.
pub async fn shop() -> SharedState {
    Arc::new(shop_state().await)
}

/// The same shop, whose assistant talks to `openrouter` (a stand-in started by the test on this
/// PC) instead of OpenRouter.
pub async fn shop_with_openrouter(openrouter: &str) -> SharedState {
    let mut state = shop_state().await;
    state.openrouter_url = openrouter.to_string();
    Arc::new(state)
}

/// Make announcing a change to the other PCs fail, as a full disk or a database held by an
/// exchange would. What writes a record and announces it must then do neither.
pub async fn break_announcements(state: &SharedState) {
    sqlx::query(
        "CREATE TRIGGER test_no_announcement BEFORE INSERT ON change_log
         BEGIN SELECT RAISE(ABORT, 'database or disk is full'); END",
    )
    .execute(&state.db)
    .await
    .unwrap();
}

pub async fn mend_announcements(state: &SharedState) {
    sqlx::query("DROP TRIGGER test_no_announcement").execute(&state.db).await.unwrap();
}

/// Run a statement on the shop's database: to set up more than the screens could in a test.
pub async fn execute(state: &SharedState, sql: &str) {
    sqlx::query(sql).execute(&state.db).await.unwrap();
}

/// Give the shop its own vehicle categories, as keys and names.
pub async fn sort_vehicles_into(state: &SharedState, categories: &[(&str, &str)]) {
    let list: Vec<_> = categories.iter().map(|(key, label)| json!({ "key": key, "label": label, "icon": "bike" })).collect();
    sqlx::query("INSERT INTO app_settings (key, value, updated_at) VALUES ($1, $2, $3)")
        .bind(crate::local_server::routes::vehicle_categories::SETTING)
        .bind(json!(list).to_string())
        .bind(Utc::now().to_rfc3339())
        .execute(&state.db)
        .await
        .unwrap();
}

/// How many changes have been announced.
pub async fn announcements(state: &SharedState) -> i64 {
    let (count,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM change_log").fetch_one(&state.db).await.unwrap();
    count
}

/// Every record a person writes, as text: what a refused write must leave as it was.
pub async fn records(state: &SharedState) -> String {
    let mut all = String::new();
    for table in [
        "app_settings", "categories", "clients", "doc_templates", "fiscal_journal", "payments", "pos_sessions", "products", "sale_lines", "sales",
        "stock_movements", "suppliers", "vehicles", "workshop_order_lines", "workshop_orders",
    ] {
        let columns: Vec<(String,)> = sqlx::query_as(&format!("SELECT name FROM pragma_table_info('{table}')"))
            .fetch_all(&state.db)
            .await
            .unwrap();
        assert!(!columns.is_empty(), "no table {table}");
        let row = columns.iter().map(|(name,)| format!("quote(\"{name}\")")).collect::<Vec<_>>().join("||'|'||");
        let rows: Vec<(String,)> =
            sqlx::query_as(&format!("SELECT {row} FROM {table} ORDER BY 1")).fetch_all(&state.db).await.unwrap();
        for (line,) in rows {
            all.push_str(&format!("{table}: {line}\n"));
        }
    }
    all
}

async fn shop_state() -> LocalState {
    // Tests would otherwise leave one key per throwaway register behind in the
    // developer's real credential store.
    std::env::set_var("MOTODESK_FISCAL_NO_KEYCHAIN", "1");

    let dir = TestDir::new("test");
    let pool = db::init_pool(&dir.join("local.db")).await.unwrap();
    db::run_migrations(&pool).await.unwrap();
    db::ensure_device_id(&pool).await.unwrap();

    sqlx::query(
        "INSERT INTO company_cache (id, company_id, name, legal_name, cached_at)
         VALUES (1, NULL, 'Garage Dupont', 'Garage Dupont SARL', $1)",
    )
    .bind(Utc::now().to_rfc3339())
    .execute(&pool)
    .await
    .unwrap();

    for (key, value) in [
        ("contact.address_line1", "\"12 rue des Motos\""),
        ("contact.postal_code", "\"35000\""),
        ("contact.city", "\"Rennes\""),
        ("legal.siret", "\"12345678900012\""),
        ("legal.legal_form", "\"EI\""),
        ("legal.ape_code", "\"4540Z\""),
        ("legal.vat_number", "\"FR12123456789\""),
        ("vat.is_subject", "true"),
        ("invoicing.payment_terms_days", "30"),
        ("invoicing.late_fee_rate_bp", "1000"),
        ("invoicing.recovery_indemnity_eur", "40"),
    ] {
        sqlx::query("INSERT INTO app_settings (key, value, updated_at) VALUES ($1,$2,$3)")
            .bind(key)
            .bind(value)
            .bind(Utc::now().to_rfc3339())
            .execute(&pool)
            .await
            .unwrap();
    }

    state_in(pool, dir, None, None)
}

/// A catalogue row the till can scan. Stock is a whole unit; services skip it.
pub async fn insert_product(
    state: &SharedState,
    name: &str,
    sku: Option<&str>,
    stock: i64,
    is_service: bool,
    selling_ttc_cents: i64,
    vat_rate_bp: i64,
) -> Uuid {
    let id = Uuid::new_v4();
    let now = Utc::now().to_rfc3339();
    sqlx::query(
        r#"
        INSERT INTO products (
            id, name, sku, unit, is_service, selling_price_ttc_cents, vat_rate_bp,
            stock_milli, is_active, created_at, updated_at, row_version, field_meta
        ) VALUES ($1,$2,$3,'piece',$4,$5,$6,$7,1,$8,$8,1,'{}')
        "#,
    )
    .bind(id.to_string())
    .bind(name)
    .bind(sku)
    .bind(is_service as i64)
    .bind(selling_ttc_cents)
    .bind(vat_rate_bp)
    .bind(stock * 1000)
    .bind(&now)
    .execute(&state.db)
    .await
    .unwrap();
    id
}

/// Damage one byte of a stored shared-folder chunk, as a bad disk or a meddling hand would.
///
/// The byte is XORed, not overwritten with a constant: the sealed content is random, so a
/// constant is already there once in 256 runs. Done here rather than in SQL, where joining
/// blobs with `||` would store the result as text.
pub async fn damage_shared_chunk(state: &SharedState, idx: i64) {
    let (content_id, mut data): (String, Vec<u8>) =
        sqlx::query_as("SELECT content_id, data FROM shared_file_chunks WHERE idx = $1")
            .bind(idx)
            .fetch_one(&state.db)
            .await
            .unwrap();
    // The first byte after the 12-byte nonce: ciphertext, however short the chunk is.
    data[12] ^= 0x01;
    let done = sqlx::query("UPDATE shared_file_chunks SET data = $1 WHERE content_id = $2 AND idx = $3")
        .bind(data)
        .bind(content_id)
        .bind(idx)
        .execute(&state.db)
        .await
        .unwrap();
    assert_eq!(done.rows_affected(), 1);
}

/// Trading that happened before today, which the routes cannot produce because
/// a chain refuses to go backwards. Inserted straight into the journal so
/// closures and archives can be exercised over a finished period.
///
/// The chain hashes are placeholders: nothing that uses this fixture verifies
/// them, and the verifier has its own tests over real entries.
pub async fn past_invoice(
    state: &SharedState,
    register: &Register,
    day: NaiveDate,
    ht: i64,
    vat: i64,
) {
    let seq: (i64,) = sqlx::query_as(
        "SELECT COALESCE(MAX(seq), 0) + 1 FROM fiscal_journal WHERE register_id = $1",
    )
    .bind(register.id.to_string())
    .fetch_one(&state.db)
    .await
    .unwrap();

    let payload = json!({
        "total_ht_cents": ht,
        "total_vat_cents": vat,
        "total_ttc_cents": ht + vat,
        "vat_breakdown": [{
            "rate_bp": 2_000,
            "base_ht_cents": ht,
            "vat_cents": vat,
            "total_ttc_cents": ht + vat,
        }],
    });

    let hash = format!("{:064x}", seq.0);

    sqlx::query(
        r#"
        INSERT INTO fiscal_journal (
            id, register_id, seq, event_type, occurred_at, business_day,
            payload, payload_hash, prev_hash, chain_hash, signature,
            document_ref, sale_id, total_ttc_cents, actor_id, company_id
        ) VALUES ($1,$2,$3,'invoice',$4,$5,$6,$7,$8,$9,'',$10,NULL,$11,NULL,NULL)
        "#,
    )
    .bind(Uuid::new_v4().to_string())
    .bind(register.id.to_string())
    .bind(seq.0)
    .bind(format!("{day}T10:00:00Z"))
    .bind(day.to_string())
    .bind(payload.to_string())
    .bind(&hash)
    .bind(format!("{:064x}", seq.0 - 1))
    .bind(&hash)
    .bind(format!("FA-TEST-{}", seq.0))
    .bind(ht + vat)
    .execute(&state.db)
    .await
    .unwrap();

    // Move the tip along, or the next real entry would reuse this sequence.
    sqlx::query(
        "UPDATE fiscal_counters SET last_seq = $2, last_chain_hash = $3,
                period_grand_total_cents = period_grand_total_cents + $4,
                perpetual_total_cents = perpetual_total_cents + $4
         WHERE register_id = $1",
    )
    .bind(register.id.to_string())
    .bind(seq.0)
    .bind(&hash)
    .bind(ht + vat)
    .execute(&state.db)
    .await
    .unwrap();
}

/// What a [`MemoryKeychain`] answers to a write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OnStore {
    /// Keeps the key and says so.
    Keeps,
    /// Keeps the key but answers that it did not: what Windows Credential Manager does
    /// when it shows a write later than the caller waits for it.
    KeepsButSaysNo,
    /// Keeps nothing and says so: no keychain, a locked one, a full one.
    Refuses,
}

/// A keychain held in memory, for tests of what is done with signing keys: which key a
/// till signs with, what a repair leaves behind, what a restore finds. Nothing here
/// reaches the operating system's credential store.
pub struct MemoryKeychain {
    kept: std::sync::Mutex<std::collections::HashMap<String, String>>,
    on_store: OnStore,
}

impl MemoryKeychain {
    /// An empty keychain that keeps what it is given.
    pub fn new() -> Self {
        Self::that(OnStore::Keeps)
    }

    /// An empty keychain that answers writes as told.
    pub fn that(on_store: OnStore) -> Self {
        Self { kept: Default::default(), on_store }
    }

    /// Put a key there directly, as if it had been kept at some earlier time.
    pub fn put(&self, register_code: &str, key_hex: &str) {
        self.kept.lock().unwrap().insert(register_code.to_string(), key_hex.to_string());
    }

    pub fn get(&self, register_code: &str) -> Option<String> {
        self.kept.lock().unwrap().get(register_code).cloned()
    }

    pub fn remove(&self, register_code: &str) {
        self.kept.lock().unwrap().remove(register_code);
    }
}

impl crate::local_server::fiscal::keys::SigningKeychain for MemoryKeychain {
    fn load(&self, register_code: &str) -> Option<String> {
        self.get(register_code)
    }

    fn store(&self, register_code: &str, key_hex: &str) -> anyhow::Result<()> {
        match self.on_store {
            OnStore::Keeps => {
                self.put(register_code, key_hex);
                Ok(())
            }
            OnStore::KeepsButSaysNo => {
                self.put(register_code, key_hex);
                anyhow::bail!("le trousseau du système a accepté l'écriture mais ne la conserve pas")
            }
            OnStore::Refuses => anyhow::bail!("pas de trousseau"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Elsewhere than on Windows the folder goes as the program ends, which a test cannot see.
    #[cfg(windows)]
    #[tokio::test]
    async fn the_folder_of_a_shop_goes_with_it() {
        let state = shop().await;
        let dir = state.data_dir.clone();
        assert!(dir.join("local.db").is_file());
        state.db.close().await;
        drop(state);
        assert!(!dir.exists(), "{} is left", dir.display());
    }

    #[tokio::test]
    async fn a_database_kept_after_its_state_still_opens() {
        let pool = shop().await.db.clone();
        // Two at once, so that at least one of them opens the file anew.
        let _first = pool.acquire().await.unwrap();
        let mut second = pool.acquire().await.unwrap();
        sqlx::query("SELECT COUNT(*) FROM app_settings").execute(&mut *second).await.unwrap();
    }

    #[test]
    fn a_failed_test_keeps_its_folder() {
        let (told, path) = std::sync::mpsc::channel();
        let failed = std::thread::spawn(move || {
            let dir = TestDir::new("kept");
            told.send(dir.to_path_buf()).unwrap();
            panic!("a test that fails, on purpose");
        })
        .join();
        assert!(failed.is_err());
        let dir = path.recv().unwrap();
        assert!(dir.is_dir());
        std::fs::remove_dir(dir).unwrap();
    }
}
