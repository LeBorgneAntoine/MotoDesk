//! Two PCs of one shop working: what is done on A must be on B, whatever order it arrives in
//! and however long B was away. Same harness as `network_tests` (real HTTP between them), with
//! the real till code doing the work.

use axum::extract::{Path, State};
use axum::Json;
use chrono::Utc;
use motodesk_core::entity::EntityType;
use motodesk_core::sync::{ChangeLogEntry, FieldStamp, OpKind};
use serde_json::json;
use uuid::Uuid;

use crate::local_server::{backup, db, fiscal};
use crate::local_server::local_accounts;
use crate::local_server::mesh::network_tests::serve;
use crate::local_server::mesh::{self, catchup, join, PeerInfo};
use crate::local_server::routes::catalog::{settings_delete, settings_put, settings_put_key, templates_router};
use crate::local_server::routes::pos::{checkout, CheckoutBody, CheckoutPayment};
use crate::local_server::routes::sales::{compute, LineInputBody};
use crate::local_server::state::SharedState;
use crate::local_server::sync_log::{self, field_meta_for_patch};
use crate::local_server::test_support::{insert_product, shop, state_in, TestDir};

/// A has an administrator; B has joined and has caught up.
pub(crate) async fn two_pcs() -> (SharedState, PeerInfo, SharedState) {
    let a = shop().await;
    local_accounts::setup(&a, "camille", "mot de passe admin", "mot de passe admin").await.unwrap();
    let peer_a = serve(&a).await;
    let b = shop().await;
    join::join_network(&b, "camille", "mot de passe admin", std::slice::from_ref(&peer_a)).await.unwrap();
    (a, peer_a, b)
}

/// A product on A's shelf, announced to the network as the catalogue screen would.
async fn announced_product(a: &SharedState, stock: i64) -> Uuid {
    let id = insert_product(a, "Huile", Some("HUI-1"), stock, false, 1_200, 2_000).await;
    let now = Utc::now().to_rfc3339();
    sync_log::append(
        &a.db,
        a.device_id().await.unwrap(),
        EntityType::Product,
        id,
        OpKind::Insert,
        json!({
            "id": id.to_string(), "name": "Huile", "sku": "HUI-1", "unit": "piece",
            "is_service": 0, "selling_price_ttc_cents": 1_200, "vat_rate_bp": 2_000,
            "stock_milli": stock * 1_000, "is_active": 1, "created_at": now, "updated_at": now,
        }),
        None,
    )
    .await
    .unwrap();
    id
}

async fn sell(a: &SharedState, product: Uuid, quantity_milli: i64) {
    let line = LineInputBody {
        product_id: Some(product.to_string()),
        label: Some("Huile".into()),
        quantity_milli,
        unit_price_ht_cents: 1_000,
        vat_rate_bp: 2_000,
        discount_bp: 0,
        unit_price_ttc_cents: None,
    };
    let totals = compute(std::slice::from_ref(&line)).unwrap();
    let paid = CheckoutPayment {
        amount_cents: totals.total_ttc_cents,
        method: Some("cash".into()),
        bank: None,
        cheque_drawer: None,
        notes: None,
        auth_ref: None,
    };
    let _ = checkout(
        State(a.clone()),
        Json(CheckoutBody {
            client_id: None,
            kind: None,
            notes: None,
            lines: vec![line],
            payments: vec![paid],
        }),
    )
    .await
    .unwrap();
}

async fn count(state: &SharedState, sql: &str) -> i64 {
    sqlx::query_scalar(sql).fetch_one(&state.db).await.unwrap()
}

/// Changes B received and could not apply.
async fn refused(state: &SharedState) -> Vec<String> {
    let rows: Vec<(String, String)> =
        sqlx::query_as("SELECT entity_type, payload FROM audit_log WHERE action = 'sync_op_rejected'")
            .fetch_all(&state.db)
            .await
            .unwrap();
    rows.into_iter()
        .map(|(entity, payload)| {
            let why: serde_json::Value = serde_json::from_str(&payload).unwrap();
            format!("{entity}: {}", why["error"].as_str().unwrap_or("?"))
        })
        .collect()
}

#[tokio::test]
async fn a_till_sale_moves_the_stock_on_the_other_pc() {
    let (a, peer_a, b) = two_pcs().await;
    let oil = announced_product(&a, 10).await;
    sell(&a, oil, 2_000).await;
    catchup::pull_from(&b, &peer_a).await.unwrap();

    assert_eq!(refused(&b).await, Vec::<String>::new());
    assert_eq!(count(&b, "SELECT COUNT(*) FROM sales").await, 1);
    assert_eq!(count(&b, "SELECT COUNT(*) FROM payments").await, 1);
    assert_eq!(count(&b, "SELECT COUNT(*) FROM stock_movements").await, 1);
    assert_eq!(count(&b, "SELECT stock_milli FROM products").await, 8_000);
}

#[tokio::test]
async fn the_other_pc_holds_a_copy_of_the_fiscal_journal() {
    let (a, peer_a, b) = two_pcs().await;
    let oil = announced_product(&a, 10).await;
    sell(&a, oil, 1_000).await;
    catchup::pull_from(&b, &peer_a).await.unwrap();

    let mine = count(&a, "SELECT COUNT(*) FROM fiscal_journal").await;
    assert!(mine >= 3, "opening, receipt, payment");
    assert_eq!(count(&b, "SELECT COUNT(*) FROM fiscal_registers").await, 1);
    assert_eq!(count(&b, "SELECT COUNT(*) FROM fiscal_journal").await, mine);
    assert_eq!(refused(&b).await, Vec::<String>::new());

    // The copy verifies on its own: chain and signatures.
    let report = fiscal::verify_all(&b).await.unwrap();
    assert!(report.ok, "{:?}", report.registers);
    assert!(report.registers[0].signatures_verified >= 3);
}

/// A till opened before its opening entry was sent: starting the application sends it.
#[tokio::test]
async fn journal_entries_never_sent_are_sent_at_startup() {
    let (a, peer_a, b) = two_pcs().await;
    let oil = announced_product(&a, 10).await;
    sell(&a, oil, 1_000).await;
    sqlx::query(
        "DELETE FROM change_log WHERE entity_type = 'fiscal_entry'
          AND json_extract(payload, '$.event_type') = 'register_opened'",
    )
    .execute(&a.db)
    .await
    .unwrap();

    assert_eq!(fiscal::announce_unsent(&a).await.unwrap(), 1);
    assert_eq!(fiscal::announce_unsent(&a).await.unwrap(), 0, "only once");

    catchup::pull_from(&b, &peer_a).await.unwrap();
    let mine = count(&a, "SELECT COUNT(*) FROM fiscal_journal").await;
    assert_eq!(count(&b, "SELECT COUNT(*) FROM fiscal_journal").await, mine);
}

pub(crate) fn op(device: Uuid, seq: i64, entity_type: EntityType, id: Uuid, payload: serde_json::Value) -> ChangeLogEntry {
    ChangeLogEntry {
        id: Uuid::new_v4(),
        device_id: device,
        seq,
        entity_type,
        entity_id: id,
        op: OpKind::Insert,
        field_meta: field_meta_for_patch(&Default::default(), &payload, device),
        payload,
        created_at: Utc::now(),
        synced_to_cloud: false,
        relayed: false,
    }
}

/// A vehicle recorded on one PC for a customer created on another: a PC catching up is sent
/// one device's changes and then the other's, so the vehicle can come first.
#[tokio::test]
async fn a_late_pc_keeps_records_that_arrive_before_what_they_refer_to() {
    let (a, peer_a, b) = two_pcs().await;
    // The vehicle's device sorts before the customer's: it is served first.
    let first = Uuid::from_u128(1);
    let second = Uuid::from_u128(u128::MAX);
    let client = Uuid::new_v4();
    let vehicle = Uuid::new_v4();
    mesh::apply_batch(
        &a,
        vec![op(second, 1, EntityType::Client, client, json!({ "id": client.to_string(), "last_name": "Girard" }))],
    )
    .await
    .unwrap();
    mesh::apply_batch(
        &a,
        vec![op(
            first,
            1,
            EntityType::Vehicle,
            vehicle,
            json!({ "id": vehicle.to_string(), "client_id": client.to_string(), "brand": "Yamaha", "model": "MT-07" }),
        )],
    )
    .await
    .unwrap();

    catchup::pull_from(&b, &peer_a).await.unwrap();
    assert_eq!(count(&b, "SELECT COUNT(*) FROM clients").await, 1);
    assert_eq!(count(&b, "SELECT COUNT(*) FROM vehicles").await, 1, "{:?}", refused(&b).await);
}

/// B missed changes while off, then received a newer one by push before it caught up.
#[tokio::test]
async fn a_pc_that_missed_changes_still_gets_them_after_a_newer_one() {
    let (a, peer_a, b) = two_pcs().await;
    let device = Uuid::new_v4();
    let name = |n: &str, seq: i64| {
        let id = Uuid::new_v4();
        op(device, seq, EntityType::Client, id, json!({ "id": id.to_string(), "last_name": n }))
    };
    let history = vec![name("Bernard", 1), name("Moreau", 2), name("Girard", 3)];
    mesh::apply_batch(&a, history.clone()).await.unwrap();
    // Only the last one reaches B directly.
    mesh::apply_batch(&b, vec![history[2].clone()]).await.unwrap();

    catchup::pull_from(&b, &peer_a).await.unwrap();
    assert_eq!(count(&b, "SELECT COUNT(*) FROM clients").await, 3);
}

/// A deletion can overtake the creation it follows (pushed live while the creation is still to
/// be caught up). The row must end up deleted, not come back.
#[tokio::test]
async fn a_deletion_that_overtakes_its_creation_still_deletes() {
    let b = shop().await;
    let device = Uuid::new_v4();
    let id = Uuid::new_v4();
    let created = op(device, 1, EntityType::Client, id, json!({ "id": id.to_string(), "last_name": "Moreau" }));
    let mut deleted = op(device, 2, EntityType::Client, id, json!({ "id": id.to_string() }));
    deleted.op = OpKind::Delete;

    mesh::apply_batch(&b, vec![deleted]).await.unwrap();
    mesh::apply_batch(&b, vec![created]).await.unwrap();

    assert_eq!(count(&b, "SELECT COUNT(*) FROM clients WHERE deleted_at IS NULL").await, 0);
    assert_eq!(count(&b, "SELECT COUNT(*) FROM sync_deferred").await, 0);
}

async fn references(state: &SharedState) -> Vec<String> {
    let rows: Vec<(String,)> = sqlx::query_as("SELECT reference FROM sales ORDER BY reference")
        .fetch_all(&state.db)
        .await
        .unwrap();
    rows.into_iter().map(|(r,)| r).collect()
}

/// A is restored from a backup taken before its last sale. It must not give that sale's number
/// to the next one, and gets the lost sale back from B.
#[tokio::test]
async fn a_restored_pc_does_not_reuse_invoice_numbers() {
    let (a, peer_a, b) = two_pcs().await;
    let oil = announced_product(&a, 10).await;
    sell(&a, oil, 1_000).await;
    let dir = TestDir::new("restored");
    let copy = dir.join("backup.db");
    sqlx::query("VACUUM INTO $1").bind(copy.to_string_lossy().into_owned()).execute(&a.db).await.unwrap();
    sell(&a, oil, 1_000).await;
    catchup::pull_from(&b, &peer_a).await.unwrap();
    let before = references(&a).await;
    assert_eq!(before.len(), 2);

    // The restore, as the next start does it.
    std::fs::rename(&copy, dir.join("local.db.incoming")).unwrap();
    assert!(backup::apply_pending_restore(&dir).unwrap());
    let pool = db::init_pool(&dir.join("local.db")).await.unwrap();
    backup::finish_restore(&pool, &dir).await.unwrap();
    let mut state = state_in(pool, dir, a.mesh_secret.read().await.clone(), *a.company_id.read().await);
    state.cloud_url = a.cloud_url.clone();
    let restored: SharedState = std::sync::Arc::new(state);
    assert_ne!(restored.device_id().await.unwrap(), a.device_id().await.unwrap());

    let peer_b = serve(&b).await;
    catchup::pull_from(&restored, &peer_b).await.unwrap();
    assert_eq!(references(&restored).await, before, "the sale made after the backup is back");

    let oil_row = oil;
    sell(&restored, oil_row, 1_000).await;
    let after = references(&restored).await;
    assert_eq!(after.len(), 3);
    let unique: std::collections::HashSet<_> = after.iter().collect();
    assert_eq!(unique.len(), 3, "{after:?}");

    let report = fiscal::verify_all(&restored).await.unwrap();
    assert!(report.ok, "{:?}", report.registers);
    assert_eq!(report.registers.len(), 2, "the old till and the new one");

    // And the other PC takes the new till's work without complaint.
    let peer_restored = serve(&restored).await;
    catchup::pull_from(&b, &peer_restored).await.unwrap();
    assert_eq!(references(&b).await, after);
    assert_eq!(refused(&b).await, Vec::<String>::new());
    assert_eq!(count(&b, "SELECT stock_milli FROM products").await, 7_000);
}

const CITY: &str = "contact.city";

/// A setting saved on a PC as the settings screen would.
async fn set_city(pc: &SharedState, city: &str) {
    let _ = settings_put_key(State(pc.clone()), Path(CITY.into()), Json(json!({ "value": city }))).await.unwrap();
}

/// "Réinitialiser" on the settings screen.
async fn reset_city(pc: &SharedState) {
    settings_delete(State(pc.clone()), Path(CITY.into())).await.unwrap();
}

/// The city this PC prints; `None` when the setting was reset.
async fn city(pc: &SharedState) -> Option<String> {
    sqlx::query_scalar("SELECT json_extract(value, '$') FROM app_settings WHERE key = $1 AND deleted_at IS NULL")
        .bind(CITY)
        .fetch_optional(&pc.db)
        .await
        .unwrap()
}

#[tokio::test]
async fn a_setting_reset_on_one_pc_is_reset_on_the_other() {
    let (a, peer_a, b) = two_pcs().await;
    set_city(&a, "Nantes").await;
    catchup::pull_from(&b, &peer_a).await.unwrap();
    assert_eq!(city(&b).await.as_deref(), Some("Nantes"));

    reset_city(&a).await;
    catchup::pull_from(&b, &peer_a).await.unwrap();
    assert_eq!(city(&b).await, None);
    assert_eq!(count(&b, "SELECT COUNT(*) FROM sync_deferred").await, 0);

    // Unlike a deleted record, a setting can be given a value again, the same one included.
    set_city(&a, "Nantes").await;
    catchup::pull_from(&b, &peer_a).await.unwrap();
    assert_eq!(city(&b).await.as_deref(), Some("Nantes"));
}

/// Both PCs change a setting before hearing from each other: the later change stands on both.
#[tokio::test]
async fn the_later_of_two_changes_to_a_setting_stands_on_both_pcs() {
    let (a, peer_a, b) = two_pcs().await;
    set_city(&a, "Nantes").await;
    set_city(&b, "Vannes").await;
    catchup::pull_from(&b, &peer_a).await.unwrap();
    catchup::pull_from(&a, &serve(&b).await).await.unwrap();
    assert_eq!(city(&a).await.as_deref(), Some("Vannes"));
    assert_eq!(city(&b).await.as_deref(), Some("Vannes"));
}

/// Saving a form sends values nobody touched: that is not a change, and undoes none.
#[tokio::test]
async fn saving_a_setting_unchanged_does_not_undo_a_change_made_elsewhere() {
    let (a, peer_a, b) = two_pcs().await;
    set_city(&a, "Nantes").await;
    catchup::pull_from(&b, &peer_a).await.unwrap();
    set_city(&b, "Vannes").await;
    let form = json!({ CITY: "Nantes", "contact.postal_code": "44000" });
    let _ = settings_put(State(a.clone()), Json(form)).await.unwrap();
    catchup::pull_from(&b, &peer_a).await.unwrap();
    catchup::pull_from(&a, &serve(&b).await).await.unwrap();
    assert_eq!(city(&a).await.as_deref(), Some("Vannes"));
    assert_eq!(city(&b).await.as_deref(), Some("Vannes"));
}

fn setting_op(device: Uuid, seq: i64, kind: OpKind, minute: i64, value: &str) -> ChangeLogEntry {
    let id = Uuid::new_v5(&Uuid::NAMESPACE_OID, CITY.as_bytes());
    let payload = match kind {
        OpKind::Delete => json!({ "key": CITY }),
        _ => json!({ "key": CITY, "value": value }),
    };
    let mut change = op(device, seq, EntityType::AppSetting, id, payload);
    change.op = kind;
    // Later than anything the fixture wrote.
    change.created_at = Utc::now() + chrono::Duration::minutes(minute);
    change
}

/// A write, a reset and a new write end the same way whatever order they are received in, on a
/// PC that has the setting and on one that never did.
#[tokio::test]
async fn a_setting_ends_the_same_whatever_order_its_changes_arrive_in() {
    let device = Uuid::new_v4();
    let history = [
        setting_op(device, 1, OpKind::Update, 1, "Nantes"),
        setting_op(device, 2, OpKind::Delete, 2, ""),
        setting_op(device, 3, OpKind::Update, 3, "Vannes"),
    ];
    for (length, expected) in [(2, None), (3, Some("Vannes"))] {
        for order in [[0, 1, 2], [0, 2, 1], [1, 0, 2], [1, 2, 0], [2, 0, 1], [2, 1, 0]] {
            for had_it in [true, false] {
                let b = shop().await;
                if !had_it {
                    sqlx::query("DELETE FROM app_settings WHERE key = $1").bind(CITY).execute(&b.db).await.unwrap();
                }
                for at in order.into_iter().filter(|at| *at < length) {
                    mesh::apply_batch(&b, vec![history[at].clone()]).await.unwrap();
                }
                assert_eq!(city(&b).await.as_deref(), expected, "{order:?} of {length}, had it: {had_it}");
                assert_eq!(count(&b, "SELECT COUNT(*) FROM sync_deferred").await, 0, "{order:?}");
            }
        }
    }
}

/// Before this was fixed, a received reset was set aside for good, and every later change to
/// the same setting queued behind it. Both go through with the next changes received.
#[tokio::test]
async fn a_reset_left_waiting_by_an_earlier_version_goes_through() {
    let b = shop().await;
    let device = Uuid::new_v4();
    let reset = setting_op(device, 1, OpKind::Delete, 1, "");
    let again = setting_op(device, 2, OpKind::Update, 2, "Vannes");
    for waiting in [&reset, &again] {
        sqlx::query(
            "INSERT INTO change_log (id, device_id, seq, entity_type, entity_id, op, payload, field_meta, created_at, synced_to_cloud, relayed)
             VALUES ($1,$2,$3,'app_setting',$4,$5,$6,'{}',$7,0,0)",
        )
        .bind(waiting.id.to_string())
        .bind(device.to_string())
        .bind(waiting.seq)
        .bind(waiting.entity_id.to_string())
        .bind(waiting.op.as_str())
        .bind(waiting.payload.to_string())
        .bind(waiting.created_at.to_rfc3339())
        .execute(&b.db)
        .await
        .unwrap();
        sqlx::query("INSERT INTO sync_deferred (change_id, entity_type, entity_id, deferred_at) VALUES ($1,'app_setting',$2,$3)")
            .bind(waiting.id.to_string())
            .bind(waiting.entity_id.to_string())
            .bind(Utc::now().to_rfc3339())
            .execute(&b.db)
            .await
            .unwrap();
    }

    let client = Uuid::new_v4();
    let unrelated = op(device, 3, EntityType::Client, client, json!({ "id": client.to_string(), "last_name": "Girard" }));
    mesh::apply_batch(&b, vec![unrelated]).await.unwrap();

    assert_eq!(city(&b).await.as_deref(), Some("Vannes"));
    assert_eq!(count(&b, "SELECT COUNT(*) FROM sync_deferred").await, 0);
}

/// « Payée » is not sent with the payment, and a sealed document takes no later change: the
/// other PC works it out from what it holds. It used to go on showing the invoice as unpaid.
#[tokio::test]
async fn an_invoice_paid_on_one_pc_is_paid_on_the_other_until_the_payment_is_taken_back() {
    use crate::local_server::routes::sales::tests::{new_draft, pay, seal};
    use crate::local_server::routes::sales::reverse_payment;

    let (a, peer_a, b) = two_pcs().await;
    let id = new_draft(&a).await;
    let sale = seal(&a, id).await;
    let total = sale["total_ttc_cents"].as_i64().unwrap();
    let status_on_b = || async {
        sqlx::query_scalar::<_, String>("SELECT status FROM sales").fetch_one(&b.db).await.unwrap()
    };

    pay(&a, id, total - 100, "cash").await;
    catchup::pull_from(&b, &peer_a).await.unwrap();
    assert_eq!(status_on_b().await, "invoice", "part paid is not paid");

    let last = pay(&a, id, 100, "cash").await;
    catchup::pull_from(&b, &peer_a).await.unwrap();
    assert_eq!(status_on_b().await, "paid");

    let last_id = Uuid::parse_str(last["id"].as_str().unwrap()).unwrap();
    let _ = reverse_payment(State(a.clone()), Path(last_id)).await.unwrap();
    catchup::pull_from(&b, &peer_a).await.unwrap();
    assert_eq!(status_on_b().await, "invoice");
    assert_eq!(refused(&b).await, Vec::<String>::new());
}


// ---- Starter templates ----------------------------------------------------------------------

const STARTER: Uuid = Uuid::from_u128(0x5ca1ab1e_0000_4000_8000_000000000002);

/// One request to `/api/templates`, and what it answered.
async fn templates(state: &SharedState, method: &str, path: &str, body: serde_json::Value) -> serde_json::Value {
    use tower::ServiceExt;

    let request = axum::http::Request::builder()
        .method(method)
        .uri(path)
        .header("content-type", "application/json")
        .body(axum::body::Body::from(if body.is_null() { String::new() } else { body.to_string() }))
        .unwrap();
    let answer = templates_router().with_state(state.clone()).oneshot(request).await.unwrap();
    let status = answer.status();
    let bytes = axum::body::to_bytes(answer.into_body(), 1 << 20).await.unwrap();
    assert!(status.is_success(), "{method} {path}: {status} {}", String::from_utf8_lossy(&bytes));
    serde_json::from_slice(&bytes).unwrap_or_default()
}

/// A PC gives itself the starter it has never had, as the interface asks it to.
async fn give_itself_a_starter(state: &SharedState) -> i64 {
    let starter = json!([{ "id": STARTER, "name": "Devis atelier", "kind": "devis", "schema": { "version": 1 }, "make_default": true }]);
    templates(state, "POST", "/starters", starter).await["added"].as_i64().unwrap()
}

/// The starter as a PC holds it: its name, whether archived and deleted, and its layout.
async fn held(state: &SharedState) -> (String, i64, bool, String) {
    assert_eq!(count(state, "SELECT COUNT(*) FROM doc_templates").await, 1);
    sqlx::query_as("SELECT name, is_archived, deleted_at IS NOT NULL, schema FROM doc_templates")
        .fetch_one(&state.db)
        .await
        .unwrap()
}

async fn rename_then_archive(state: &SharedState) {
    let path = format!("/{STARTER}");
    let mut changed = json!({ "name": "Devis moto", "kind": "devis", "schema": { "version": 1 } });
    templates(state, "PATCH", &path, changed.clone()).await;
    changed["is_archived"] = json!(true);
    changed["is_default"] = json!(false);
    templates(state, "PATCH", &path, changed).await;
}

#[tokio::test]
async fn two_pcs_that_give_themselves_the_starters_hold_one_of_each() {
    let (a, peer_a, b) = two_pcs().await;
    assert_eq!(give_itself_a_starter(&a).await, 1);
    assert_eq!(give_itself_a_starter(&b).await, 1);
    catchup::pull_from(&b, &peer_a).await.unwrap();
    assert_eq!(held(&a).await, held(&b).await);
    assert_eq!(count(&a, "SELECT COUNT(*) FROM change_log WHERE entity_type = 'doc_template'").await, 0);
}

#[tokio::test]
async fn what_one_pc_did_to_a_starter_stands_on_a_pc_that_already_had_its_own() {
    let (a, peer_a, b) = two_pcs().await;
    give_itself_a_starter(&b).await;
    give_itself_a_starter(&a).await;
    rename_then_archive(&a).await;
    catchup::pull_from(&b, &peer_a).await.unwrap();
    assert_eq!(held(&b).await, ("Devis moto".to_string(), 1, false, r#"{"version":1}"#.to_string()));

    templates(&a, "DELETE", &format!("/{STARTER}"), serde_json::Value::Null).await;
    catchup::pull_from(&b, &peer_a).await.unwrap();
    assert!(held(&b).await.2, "deleted on B too");
    assert_eq!(give_itself_a_starter(&b).await, 0);
}

#[tokio::test]
async fn a_pc_that_gets_the_changes_first_does_not_lay_its_own_starter_over_them() {
    let (a, peer_a, b) = two_pcs().await;
    give_itself_a_starter(&a).await;
    rename_then_archive(&a).await;
    catchup::pull_from(&b, &peer_a).await.unwrap();
    assert_eq!(give_itself_a_starter(&b).await, 0);
    assert_eq!(held(&b).await, ("Devis moto".to_string(), 1, false, r#"{"version":1}"#.to_string()));
}

/// The deletion reaches a PC that never had the starter: it waits, and takes it as it is made.
#[tokio::test]
async fn a_starter_deleted_elsewhere_is_not_brought_back_by_a_new_pc() {
    let (a, peer_a, b) = two_pcs().await;
    give_itself_a_starter(&a).await;
    templates(&a, "DELETE", &format!("/{STARTER}"), serde_json::Value::Null).await;
    catchup::pull_from(&b, &peer_a).await.unwrap();

    give_itself_a_starter(&b).await;
    assert!(held(&b).await.2, "deleted as soon as it is made");
    assert_eq!(count(&b, "SELECT COUNT(*) FROM sync_deferred").await, 0);
}

/// A PC whose clock was a month ahead wrote a setting. Later, with every clock right, the shop
/// changes it on another PC. That change used to be refused by the PCs holding the later date,
/// and the shop printed two different cities for good.
#[tokio::test]
async fn a_change_made_after_a_clock_was_ahead_stands_on_every_pc() {
    let (a, peer_a, b) = two_pcs().await;
    let wrong_clock = Uuid::new_v4();
    let ahead = setting_op(wrong_clock, 1, OpKind::Update, 60 * 24 * 30, "Nantes");
    mesh::apply_batch(&a, vec![ahead.clone()]).await.unwrap();
    mesh::apply_batch(&b, vec![ahead]).await.unwrap();

    set_city(&b, "Vannes").await;
    catchup::pull_from(&a, &serve(&b).await).await.unwrap();
    catchup::pull_from(&b, &peer_a).await.unwrap();
    assert_eq!(city(&a).await.as_deref(), Some("Vannes"));
    assert_eq!(city(&b).await.as_deref(), Some("Vannes"));

    // A reset is a change too.
    reset_city(&a).await;
    catchup::pull_from(&b, &peer_a).await.unwrap();
    assert_eq!(city(&b).await, None);
}

async fn product_name(pc: &SharedState, id: Uuid) -> String {
    sqlx::query_scalar("SELECT name FROM products WHERE id = $1").bind(id.to_string()).fetch_one(&pc.db).await.unwrap()
}

/// The same for a record: its fields carry their own dates.
#[tokio::test]
async fn a_record_edited_after_a_clock_was_ahead_is_the_same_on_every_pc() {
    let (a, peer_a, b) = two_pcs().await;
    let oil = announced_product(&a, 10).await;
    catchup::pull_from(&b, &peer_a).await.unwrap();

    let wrong_clock = Uuid::new_v4();
    let month = Utc::now() + chrono::Duration::days(30);
    let mut ahead = op(wrong_clock, 1, EntityType::Product, oil, json!({ "id": oil.to_string(), "name": "Huile BIO" }));
    ahead.op = OpKind::Update;
    ahead.created_at = month;
    ahead.field_meta = [("name".to_string(), FieldStamp::new(month, wrong_clock))].into();
    mesh::apply_batch(&a, vec![ahead.clone()]).await.unwrap();
    mesh::apply_batch(&b, vec![ahead]).await.unwrap();
    assert_eq!((product_name(&a, oil).await, product_name(&b, oil).await), ("Huile BIO".into(), "Huile BIO".into()));

    // The shop renames it on B, with a right clock.
    sqlx::query("UPDATE products SET name = 'Huile 5W' WHERE id = $1").bind(oil.to_string()).execute(&b.db).await.unwrap();
    let device = b.device_id().await.unwrap();
    sync_log::append(&b.db, device, EntityType::Product, oil, OpKind::Update, json!({ "id": oil.to_string(), "name": "Huile 5W" }), None)
        .await
        .unwrap();
    catchup::pull_from(&a, &serve(&b).await).await.unwrap();
    assert_eq!(product_name(&a, oil).await, "Huile 5W");
    assert_eq!(product_name(&b, oil).await, "Huile 5W");
    assert_eq!(refused(&a).await, Vec::<String>::new());
}

async fn stored_stamps(pc: &SharedState, entity: Uuid) -> String {
    sqlx::query_scalar("SELECT field_meta FROM change_log WHERE entity_id = $1 AND op = 'insert'")
        .bind(entity.to_string())
        .fetch_one(&pc.db)
        .await
        .unwrap()
}

/// A creation's stamps are its date and author, repeated for every field: the log keeps none, and
/// the PC that receives it works them out again, so an older edit from elsewhere still loses to it.
#[tokio::test]
async fn a_creation_is_kept_and_sent_without_stamps_and_the_other_pcs_work_them_out() {
    let (a, peer_a, b) = two_pcs().await;
    let oil = announced_product(&a, 10).await;
    assert_eq!(stored_stamps(&a, oil).await, "{}");

    catchup::pull_from(&b, &peer_a).await.unwrap();
    assert_eq!(product_name(&b, oil).await, "Huile");
    // It reaches B as it is kept on A, and is kept so on B too (B relays it to a third PC).
    assert_eq!(stored_stamps(&b, oil).await, "{}");

    let created: String = sqlx::query_scalar("SELECT created_at FROM change_log WHERE entity_id = $1").bind(oil.to_string()).fetch_one(&a.db).await.unwrap();
    let created = chrono::DateTime::parse_from_rfc3339(&created).unwrap().with_timezone(&Utc);
    let kept: String = sqlx::query_scalar("SELECT field_meta FROM products WHERE id = $1").bind(oil.to_string()).fetch_one(&b.db).await.unwrap();
    let kept: motodesk_core::sync::FieldMetaMap = serde_json::from_str(&kept).unwrap();
    let a_device = a.device_id().await.unwrap();
    assert_eq!(kept.get("name"), Some(&FieldStamp::new(created, a_device)));
    assert!(kept.contains_key("stock_milli"));

    // A rename made before the creation, by a PC that learnt of it late, does not undo it.
    let elsewhere = Uuid::new_v4();
    let mut old = op(elsewhere, 1, EntityType::Product, oil, json!({ "id": oil.to_string(), "name": "Ancien" }));
    old.op = OpKind::Update;
    old.created_at = created - chrono::Duration::days(1);
    old.field_meta = [("name".to_string(), FieldStamp::new(old.created_at, elsewhere))].into();
    mesh::apply_batch(&b, vec![old]).await.unwrap();
    assert_eq!(product_name(&b, oil).await, "Huile");
    // And one made after it does.
    let mut newer = op(elsewhere, 2, EntityType::Product, oil, json!({ "id": oil.to_string(), "name": "Huile 5W" }));
    newer.op = OpKind::Update;
    newer.created_at = created + chrono::Duration::seconds(5);
    newer.field_meta = [("name".to_string(), FieldStamp::new(newer.created_at, elsewhere))].into();
    mesh::apply_batch(&b, vec![newer]).await.unwrap();
    assert_eq!(product_name(&b, oil).await, "Huile 5W");
    assert_eq!(refused(&b).await, Vec::<String>::new());
}

/// Only what the rebuilt stamps would say is left out: a creation that carries the work of
/// several PCs keeps its stamps.
#[tokio::test]
async fn a_creation_stamped_by_several_pcs_keeps_its_stamps() {
    let (a, _, _) = two_pcs().await;
    let id = Uuid::new_v4();
    let device = a.device_id().await.unwrap();
    let other = Uuid::new_v4();
    let now = Utc::now();
    let meta: motodesk_core::sync::FieldMetaMap =
        [("name".to_string(), FieldStamp::new(now, device)), ("sku".to_string(), FieldStamp::new(now, other))].into();
    sync_log::append(&a.db, device, EntityType::Product, id, OpKind::Insert, json!({ "id": id.to_string(), "name": "A", "sku": "B" }), Some(meta))
        .await
        .unwrap();
    let kept: motodesk_core::sync::FieldMetaMap = serde_json::from_str(&stored_stamps(&a, id).await).unwrap();
    assert_eq!(kept.len(), 2);

    // The same PC, at two moments, is not "all at once" either.
    let id = Uuid::new_v4();
    let meta: motodesk_core::sync::FieldMetaMap =
        [("name".to_string(), FieldStamp::new(now, device)), ("sku".to_string(), FieldStamp::new(now + chrono::Duration::seconds(1), device))].into();
    sync_log::append(&a.db, device, EntityType::Product, id, OpKind::Insert, json!({ "id": id.to_string(), "name": "A", "sku": "B" }), Some(meta))
        .await
        .unwrap();
    let kept: motodesk_core::sync::FieldMetaMap = serde_json::from_str(&stored_stamps(&a, id).await).unwrap();
    assert_eq!(kept.len(), 2);
}
