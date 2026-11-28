//! What the data manager does on one PC must hold on the others: whatever it lets an
//! administrator write on A, B ends up with the same, or the write is refused on A.

use axum::extract::{Path, State};
use axum::Json;
use motodesk_core::entity::EntityType;
use serde_json::json;
use uuid::Uuid;

use super::*;
use crate::local_server::auth_guard::require_admin;
use crate::local_server::mesh::two_pc_tests::{op, two_pcs};
use crate::local_server::mesh::{self, catchup, PeerInfo};
use crate::local_server::test_support::shop;

/// One record of every kind the data manager lists and that PCs share.
struct Record {
    table: &'static str,
    pk: &'static str,
    id: String,
}

/// A and B hold the same records: they were recorded on A and B has caught up.
async fn two_pcs_with_records() -> (SharedState, PeerInfo, SharedState, Vec<Record>) {
    let (a, peer_a, b) = two_pcs().await;
    let id = Uuid::new_v4;
    let (client, category, product, sale) = (id(), id(), id(), id());
    let setting = "ui.test_setting";
    let setting_id = Uuid::new_v5(&Uuid::NAMESPACE_OID, setting.as_bytes());

    let seeds: Vec<(&'static str, EntityType, Uuid, serde_json::Value)> = vec![
        ("clients", EntityType::Client, client, json!({ "last_name": "Martin" })),
        ("vehicles", EntityType::Vehicle, id(), json!({ "client_id": client.to_string(), "make": "Yamaha", "model": "MT-07" })),
        ("categories", EntityType::Category, category, json!({ "name": "Freinage", "slug": "freinage" })),
        ("products", EntityType::Product, product, json!({ "name": "Huile", "unit": "piece", "stock_milli": 4_000 })),
        ("sales", EntityType::Sale, sale, json!({ "status": "draft", "document_kind": "invoice" })),
        ("sale_lines", EntityType::SaleLine, id(), json!({ "sale_id": sale.to_string(), "label": "Filtre" })),
        ("doc_templates", EntityType::DocTemplate, id(), json!({ "name": "Facture", "kind": "facture", "schema": {} })),
        ("users", EntityType::User, id(), json!({ "email": "emp@test.fr", "full_name": "Emp", "role": "employee" })),
        ("suppliers", EntityType::Supplier, id(), json!({ "name": "Motul" })),
        ("payments", EntityType::Payment, id(), json!({ "amount_cents": 100 })),
        ("workshop_orders", EntityType::WorkshopOrder, id(), json!({ "label": "Révision" })),
        ("stock_movements", EntityType::StockMovement, id(), json!({ "product_id": product.to_string(), "kind": "adjustment", "quantity_milli": 1_000 })),
        ("app_settings", EntityType::AppSetting, setting_id, json!({ "key": setting, "value": "oui" })),
    ];

    let device = Uuid::new_v4();
    let mut records = Vec::new();
    let mut ops = Vec::new();
    for (index, (table, entity, id, mut payload)) in seeds.into_iter().enumerate() {
        let (pk, key) = if table == "app_settings" { ("key", setting.to_string()) } else { ("id", id.to_string()) };
        if pk == "id" {
            payload["id"] = json!(key);
        }
        records.push(Record { table, pk, id: key });
        ops.push(op(device, index as i64 + 1, entity, id, payload));
    }
    mesh::apply_batch(&a, ops).await.unwrap();
    catchup::pull_from(&b, &peer_a).await.unwrap();
    for record in &records {
        assert_eq!(alive(&a, record).await, 1, "{} on A", record.table);
        assert_eq!(alive(&b, record).await, 1, "{} on B", record.table);
    }
    (a, peer_a, b, records)
}

async fn alive(state: &SharedState, record: &Record) -> i64 {
    let sql = format!("SELECT COUNT(*) FROM {} WHERE {} = $1 AND deleted_at IS NULL", record.table, record.pk);
    sqlx::query_scalar(&sql).bind(&record.id).fetch_one(&state.db).await.unwrap()
}

/// Empty a table as the screen does: the impact first, then the action with its token.
async fn empty(state: &SharedState, table: &str) -> LocalResult<()> {
    let admin = require_admin(state).await?;
    let Json(impact) = impact_clear(State(state.clone()), admin, Path(table.to_string())).await?;
    let admin = require_admin(state).await?;
    let body = ClearBody { confirm_token: impact.confirm_token };
    let _ = clear_table(State(state.clone()), admin, Path(table.to_string()), Json(body)).await?;
    Ok(())
}

/// Run a write as the console does: the preview first, then the statement with its token.
async fn console(state: &SharedState, sql: &str) -> LocalResult<()> {
    let admin = require_admin(state).await?;
    let Json(preview) = sql_preview(State(state.clone()), admin, Json(SqlBody { sql: sql.into() })).await?;
    let admin = require_admin(state).await?;
    let body = SqlExecuteBody { sql: sql.into(), confirm_token: preview.confirm_token.expect("a write") };
    let _ = sql_execute(State(state.clone()), admin, Json(body)).await?;
    Ok(())
}

#[tokio::test]
async fn a_table_emptied_on_one_pc_is_emptied_on_the_other_or_not_at_all() {
    let (a, peer_a, b, records) = two_pcs_with_records().await;

    let mut refused = Vec::new();
    for record in &records {
        if empty(&a, record.table).await.is_err() {
            refused.push(record.table);
        }
    }
    catchup::pull_from(&b, &peer_a).await.unwrap();

    let mut differ = Vec::new();
    for record in &records {
        let (on_a, on_b) = (alive(&a, record).await, alive(&b, record).await);
        if on_a != on_b {
            differ.push(format!("{}: {on_a} on A, {on_b} on B", record.table));
        }
    }
    assert_eq!(differ, Vec::<String>::new());
    // Their deletion cannot travel, so they stay everywhere.
    assert_eq!(refused, vec!["users", "app_settings"]);
}

#[tokio::test]
async fn emptying_a_large_table_announces_every_row() {
    let state = shop().await;
    sqlx::query(
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 5001)
         INSERT INTO clients (id, last_name, created_at, updated_at)
         SELECT printf('00000000-0000-0000-0000-%012d', i), 'Client', '2026-01-15T10:00:00+00:00', '2026-01-15T10:00:00+00:00' FROM n",
    )
    .execute(&state.db)
    .await
    .unwrap();
    sqlx::query("UPDATE sync_state SET company_id = 'c0000001-0000-0000-0000-000000000001' WHERE id = 1")
        .execute(&state.db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO cached_session (id, user_json, tokens_json, cached_at) VALUES (1, $1, '{}', '2026-01-15T10:00:00+00:00')")
        .bind(json!({ "id": "u1", "email": "admin@test.fr", "full_name": "Admin", "role": "admin" }).to_string())
        .execute(&state.db)
        .await
        .unwrap();

    empty(&state, "clients").await.unwrap();

    let announced: i64 = sqlx::query_scalar(
        "SELECT COUNT(DISTINCT entity_id) FROM change_log WHERE entity_type = 'client' AND op = 'delete'",
    )
    .fetch_one(&state.db)
    .await
    .unwrap();
    assert_eq!(announced, 5001);
}

#[tokio::test]
async fn the_console_writes_nothing_the_other_pc_would_not_get() {
    let (a, peer_a, b, _) = two_pcs_with_records().await;

    // A statement, and what it would change as each PC sees it.
    let cases = [
        ("UPDATE clients SET notes = 'à rappeler'", "SELECT COALESCE(group_concat(notes), '') FROM clients"),
        ("UPDATE products SET stock_milli = 9000", "SELECT CAST(SUM(stock_milli) AS TEXT) FROM products"),
        ("DELETE FROM suppliers", "SELECT COALESCE(group_concat(name), '') FROM suppliers WHERE deleted_at IS NULL"),
        (
            "INSERT INTO categories (id, name, slug, created_at, updated_at) VALUES ('00000000-0000-0000-0000-000000000001', 'Pneus', 'pneus', '2026-01-15', '2026-01-15')",
            "SELECT CAST(COUNT(*) AS TEXT) FROM categories",
        ),
        // The preview takes its table from the first INTO it sees, comment or not.
        (
            "INSERT /* INTO company_cache */ INTO suppliers (id, name, created_at, updated_at) VALUES ('00000000-0000-0000-0000-000000000002', 'Bosch', '2026-01-15', '2026-01-15')",
            "SELECT CAST(COUNT(*) AS TEXT) FROM suppliers WHERE name = 'Bosch'",
        ),
    ];

    let mut answers = Vec::new();
    for (sql, _) in cases {
        answers.push(console(&a, sql).await);
    }
    catchup::pull_from(&b, &peer_a).await.unwrap();

    let mut differ = Vec::new();
    for (sql, seen) in cases {
        let on_a: String = sqlx::query_scalar(seen).fetch_one(&a.db).await.unwrap();
        let on_b: String = sqlx::query_scalar(seen).fetch_one(&b.db).await.unwrap();
        if on_a != on_b {
            differ.push(format!("{sql}\n  A: {on_a}\n  B: {on_b}"));
        }
    }
    assert!(differ.is_empty(), "the PCs disagree after:\n{}", differ.join("\n"));
    for ((sql, _), answer) in cases.iter().zip(answers) {
        match answer {
            Err(LocalError::BadRequest(why)) => assert!(why.contains("partagée entre les postes"), "{sql}: {why}"),
            other => panic!("{sql}: should be refused with an explanation, got {other:?}"),
        }
    }

    // What stays on this PC can still be written.
    console(&a, "UPDATE company_cache SET name = 'Garage Durand'").await.unwrap();
}
