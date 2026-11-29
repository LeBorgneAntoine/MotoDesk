//! Suppliers and stock ledger (receptions / adjustments).

use axum::{
    extract::{Path, Query, State},
    http::StatusCode,
    routing::get,
    Json, Router,
};
use chrono::Utc;
use motodesk_core::entity::EntityType;
use motodesk_core::sync::OpKind;
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use crate::local_server::error::{LocalError, LocalResult};
use crate::local_server::state::SharedState;
use crate::local_server::sync_log;

pub fn router() -> Router<SharedState> {
    Router::new()
        .route("/api/suppliers", get(list_suppliers).post(create_supplier))
        .route(
            "/api/suppliers/:id",
            get(show_supplier).patch(update_supplier).delete(remove_supplier),
        )
        .route("/api/stock-movements", get(list_movements).post(create_movement))
}

#[derive(Debug, Deserialize)]
struct SupplierInput {
    name: String,
    contact: Option<String>,
    phone: Option<String>,
    email: Option<String>,
    address: Option<String>,
    notes: Option<String>,
}

#[derive(Debug, Deserialize)]
struct MovementInput {
    product_id: String,
    supplier_id: Option<String>,
    kind: Option<String>,
    /// Signed thousandths: positive receives stock, negative is an issue.
    quantity_milli: i64,
    unit_cost_ht_cents: Option<i64>,
    reason: Option<String>,
}

#[derive(Debug, Deserialize, Default)]
struct MovementQuery {
    product_id: Option<String>,
}

async fn list_suppliers(State(state): State<SharedState>) -> LocalResult<Json<Value>> {
    let rows: Vec<(String, String, Option<String>, Option<String>, Option<String>, String)> =
        sqlx::query_as(
            r#"SELECT id, name, contact, phone, email, updated_at
               FROM suppliers WHERE deleted_at IS NULL ORDER BY name"#,
        )
        .fetch_all(&state.db)
        .await?;
    Ok(Json(json!(rows
        .into_iter()
        .map(|(id, name, contact, phone, email, updated_at)| json!({
            "id": id, "name": name, "contact": contact, "phone": phone,
            "email": email, "updated_at": updated_at
        }))
        .collect::<Vec<_>>())))
}

async fn show_supplier(
    State(state): State<SharedState>,
    Path(id): Path<Uuid>,
) -> LocalResult<Json<Value>> {
    let row: Option<(
        String,
        String,
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
        String,
        String,
    )> = sqlx::query_as(
        r#"SELECT id, name, contact, phone, email, address, notes, created_at, updated_at
           FROM suppliers WHERE id = $1 AND deleted_at IS NULL"#,
    )
    .bind(id.to_string())
    .fetch_optional(&state.db)
    .await?;
    let Some(r) = row else {
        return Err(LocalError::NotFound);
    };
    Ok(Json(json!({
        "id": r.0, "name": r.1, "contact": r.2, "phone": r.3, "email": r.4,
        "address": r.5, "notes": r.6, "created_at": r.7, "updated_at": r.8
    })))
}

async fn create_supplier(
    State(state): State<SharedState>,
    Json(body): Json<SupplierInput>,
) -> LocalResult<(StatusCode, Json<Value>)> {
    let name = body.name.trim();
    if name.is_empty() {
        return Err(LocalError::BadRequest("le nom du fournisseur est requis".into()));
    }
    let id = Uuid::new_v4();
    let now = Utc::now().to_rfc3339();
    let device_id = state.device_id().await?;
    let mut tx = state.db.begin_with("BEGIN IMMEDIATE").await?;
    sqlx::query(
        r#"INSERT INTO suppliers (id, name, contact, phone, email, address, notes, created_at, updated_at)
           VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$8)"#,
    )
    .bind(id.to_string())
    .bind(name)
    .bind(&body.contact)
    .bind(&body.phone)
    .bind(&body.email)
    .bind(&body.address)
    .bind(&body.notes)
    .bind(&now)
    .execute(&mut *tx)
    .await?;
    let payload = json!({
        "id": id, "name": name, "contact": body.contact, "phone": body.phone,
        "email": body.email, "address": body.address, "notes": body.notes,
        "created_at": now, "updated_at": now
    });
    let _ = sync_log::append_in_tx(
        &mut tx,
        device_id,
        EntityType::Supplier,
        id,
        OpKind::Insert,
        payload.clone(),
        None,
    )
    .await?;
    tx.commit().await?;
    state.notify_sync();
    Ok((StatusCode::CREATED, Json(payload)))
}

async fn update_supplier(
    State(state): State<SharedState>,
    Path(id): Path<Uuid>,
    Json(body): Json<SupplierInput>,
) -> LocalResult<Json<Value>> {
    let now = Utc::now().to_rfc3339();
    let device_id = state.device_id().await?;
    let mut tx = state.db.begin_with("BEGIN IMMEDIATE").await?;
    let r = sqlx::query(
        r#"UPDATE suppliers SET name=$2, contact=$3, phone=$4, email=$5, address=$6, notes=$7,
           updated_at=$8, row_version = row_version + 1
           WHERE id=$1 AND deleted_at IS NULL"#,
    )
    .bind(id.to_string())
    .bind(body.name.trim())
    .bind(&body.contact)
    .bind(&body.phone)
    .bind(&body.email)
    .bind(&body.address)
    .bind(&body.notes)
    .bind(&now)
    .execute(&mut *tx)
    .await?;
    if r.rows_affected() == 0 {
        return Err(LocalError::NotFound);
    }
    let payload = json!({
        "id": id, "name": body.name.trim(), "contact": body.contact, "phone": body.phone,
        "email": body.email, "address": body.address, "notes": body.notes, "updated_at": now
    });
    sync_log::append_in_tx(&mut tx, device_id, EntityType::Supplier, id, OpKind::Update, payload, None).await?;
    tx.commit().await?;
    state.notify_sync();
    show_supplier(State(state), Path(id)).await
}

async fn remove_supplier(
    State(state): State<SharedState>,
    Path(id): Path<Uuid>,
) -> LocalResult<StatusCode> {
    let now = Utc::now().to_rfc3339();
    let device_id = state.device_id().await?;
    let mut tx = state.db.begin_with("BEGIN IMMEDIATE").await?;
    let r = sqlx::query(
        "UPDATE suppliers SET deleted_at=$2, updated_at=$2 WHERE id=$1 AND deleted_at IS NULL",
    )
    .bind(id.to_string())
    .bind(&now)
    .execute(&mut *tx)
    .await?;
    if r.rows_affected() == 0 {
        return Err(LocalError::NotFound);
    }
    let _ = sync_log::append_in_tx(
        &mut tx,
        device_id,
        EntityType::Supplier,
        id,
        OpKind::Delete,
        json!({ "id": id }),
        None,
    )
    .await?;
    tx.commit().await?;
    state.notify_sync();
    Ok(StatusCode::NO_CONTENT)
}

async fn list_movements(
    State(state): State<SharedState>,
    Query(q): Query<MovementQuery>,
) -> LocalResult<Json<Value>> {
    let rows: Vec<(
        String,
        String,
        Option<String>,
        String,
        i64,
        Option<i64>,
        Option<String>,
        String,
        Option<String>,
    )> = sqlx::query_as(
        r#"
        SELECT m.id, m.product_id, m.supplier_id, m.kind, m.quantity_milli,
               m.unit_cost_ht_cents, m.reason, m.created_at, p.name
        FROM stock_movements m
        LEFT JOIN products p ON p.id = m.product_id
        WHERE m.deleted_at IS NULL AND ($1 IS NULL OR m.product_id = $1)
        ORDER BY m.created_at DESC
        LIMIT 200
        "#,
    )
    .bind(q.product_id.as_deref())
    .fetch_all(&state.db)
    .await?;
    Ok(Json(json!(rows
        .into_iter()
        .map(|(id, product_id, supplier_id, kind, qty, cost, reason, created_at, product_name)| {
            json!({
                "id": id, "product_id": product_id, "supplier_id": supplier_id,
                "kind": kind, "quantity_milli": qty, "unit_cost_ht_cents": cost,
                "reason": reason, "created_at": created_at, "product_name": product_name
            })
        })
        .collect::<Vec<_>>())))
}

async fn create_movement(
    State(state): State<SharedState>,
    Json(body): Json<MovementInput>,
) -> LocalResult<(StatusCode, Json<Value>)> {
    if body.quantity_milli == 0 {
        return Err(LocalError::BadRequest("quantité nulle".into()));
    }
    let kind = match body.kind.as_deref() {
        Some("reception") | Some("adjustment") | Some("inventory") | Some("sale") | Some("credit") => {
            body.kind.clone().unwrap()
        }
        _ => "reception".to_string(),
    };
    let id = Uuid::new_v4();
    let now = Utc::now().to_rfc3339();
    let device_id = state.device_id().await?;
    let mut tx = state.db.begin_with("BEGIN IMMEDIATE").await?;
    sqlx::query(
        r#"INSERT INTO stock_movements (
            id, product_id, supplier_id, kind, quantity_milli, unit_cost_ht_cents,
            reason, created_at, updated_at
        ) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$8)"#,
    )
    .bind(id.to_string())
    .bind(&body.product_id)
    .bind(&body.supplier_id)
    .bind(&kind)
    .bind(body.quantity_milli)
    .bind(body.unit_cost_ht_cents)
    .bind(&body.reason)
    .bind(&now)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        r#"UPDATE products SET stock_milli = stock_milli + $2, updated_at = $3,
           row_version = row_version + 1
           WHERE id = $1 AND is_service = 0 AND deleted_at IS NULL"#,
    )
    .bind(&body.product_id)
    .bind(body.quantity_milli)
    .bind(&now)
    .execute(&mut *tx)
    .await?;

    let payload = json!({
        "id": id, "product_id": body.product_id, "supplier_id": body.supplier_id,
        "kind": kind, "quantity_milli": body.quantity_milli,
        "unit_cost_ht_cents": body.unit_cost_ht_cents, "reason": body.reason,
        "created_at": now, "updated_at": now
    });
    sync_log::append_in_tx(&mut tx, device_id, EntityType::StockMovement, id, OpKind::Insert, payload.clone(), None).await?;
    tx.commit().await?;
    state.notify_sync();
    Ok((StatusCode::CREATED, Json(payload)))
}

/// Ledger row for a sealed sale / credit note (none for a service). Does not change quantity —
/// the caller already applied `apply_stock_movements`.
pub async fn record_sale_lines(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    lines: &[crate::local_server::routes::sales::LineInputBody],
    sale_id: &str,
    kind: &str,
    now: &str,
) -> LocalResult<()> {
    for line in lines {
        let Some(pid) = line.product_id.as_deref() else {
            continue;
        };
        if line.quantity_milli == 0 {
            continue;
        }
        // A service (labour, a diagnostic) has no shelf: it must not appear in the stock history.
        sqlx::query(
            r#"INSERT INTO stock_movements (
                id, product_id, kind, quantity_milli, sale_id, created_at, updated_at
            ) SELECT $1,$2,$3,$4,$5,$6,$6
               WHERE EXISTS (SELECT 1 FROM products WHERE id = $2 AND is_service = 0)"#,
        )
        .bind(Uuid::new_v4().to_string())
        .bind(pid)
        .bind(kind)
        .bind(-line.quantity_milli)
        .bind(sale_id)
        .bind(now)
        .execute(&mut **tx)
        .await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::local_server::test_support::{break_announcements, records, shop};
    use crate::local_server::{mesh, sync_log};

    fn supplier(name: &str, phone: &str) -> Json<SupplierInput> {
        Json(SupplierInput { name: name.into(), contact: None, phone: Some(phone.into()), email: None, address: None, notes: None })
    }

    /// An edited supplier was saved and never announced: the other PCs kept the old one. No
    /// screen edits one yet, so no call of the client's reaches this.
    #[tokio::test]
    async fn an_edited_supplier_reaches_the_other_pcs_or_is_not_saved() {
        let (here, there) = (shop().await, shop().await);
        let (_, Json(made)) = create_supplier(State(here.clone()), supplier("Brembo", "01")).await.unwrap();
        let id = Uuid::parse_str(made["id"].as_str().unwrap()).unwrap();
        let _ = update_supplier(State(here.clone()), Path(id), supplier("Brembo France", "02")).await.unwrap();

        let ops = sync_log::unsynced_ops(&here.db, 100).await.unwrap();
        assert_eq!(ops.len(), 2, "the creation and the edit");
        mesh::apply_batch(&there, ops).await.unwrap();
        let (name, phone): (String, String) = sqlx::query_as("SELECT name, phone FROM suppliers WHERE id = $1")
            .bind(id.to_string())
            .fetch_one(&there.db)
            .await
            .unwrap();
        assert_eq!((name.as_str(), phone.as_str()), ("Brembo France", "02"));

        break_announcements(&here).await;
        let before = records(&here).await;
        assert!(update_supplier(State(here.clone()), Path(id), supplier("Autre", "03")).await.is_err());
        assert_eq!(records(&here).await, before, "nothing is saved that cannot be announced");
    }
}
