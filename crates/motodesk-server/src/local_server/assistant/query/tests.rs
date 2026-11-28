use serde_json::json;

use super::*;
use crate::local_server::state::SharedState;
use crate::local_server::test_support::shop;

async fn run_sql(state: &SharedState, sql: &str) {
    sqlx::query(sql).execute(&state.db).await.unwrap_or_else(|e| panic!("{sql}: {e}"));
}

async fn client(state: &SharedState, id: &str, first: &str, last: &str) {
    run_sql(
        state,
        &format!(
            "INSERT INTO clients (id, first_name, last_name, phone, created_at, updated_at)
             VALUES ('{id}', '{first}', '{last}', '06 {id}', '2026-01-05T09:00:00Z', '2026-01-05T09:00:00Z')"
        ),
    )
    .await;
}

async fn paid(state: &SharedState, id: &str, client: &str, day: &str, cents: i64) {
    let client = if client.is_empty() { "NULL".to_string() } else { format!("'{client}'") };
    run_sql(
        state,
        &format!(
            "INSERT INTO payments (id, client_id, paid_at, amount_cents, method, created_at, updated_at)
             VALUES ('{id}', {client}, '{day}T10:00:00+00:00', {cents}, 'card', '{day}', '{day}')"
        ),
    )
    .await;
}

/// Three clients and what they paid around October 2026.
async fn paying_shop() -> SharedState {
    let state = shop().await;
    client(&state, "c-dupont", "Jean", "Dupont").await;
    client(&state, "c-martin", "Léa", "Martin").await;
    client(&state, "c-petit", "Marc", "Petit").await;
    paid(&state, "p1", "c-dupont", "2026-10-02", 20_000).await;
    paid(&state, "p2", "c-dupont", "2026-10-20", 15_000).await;
    // Martin paid more, then half of it was reversed.
    paid(&state, "p3", "c-martin", "2026-10-05", 50_000).await;
    paid(&state, "p4", "c-martin", "2026-10-06", -25_000).await;
    paid(&state, "p5", "c-petit", "2026-09-30", 90_000).await;
    paid(&state, "p6", "c-petit", "2026-10-15", 30_000).await;
    // A walk-in, and a payment that was removed.
    paid(&state, "p7", "", "2026-10-10", 40_000).await;
    paid(&state, "p8", "c-petit", "2026-10-16", 99_000).await;
    run_sql(&state, "UPDATE payments SET deleted_at = '2026-10-17' WHERE id = 'p8'").await;
    state
}

fn spec(value: serde_json::Value) -> QuerySpec {
    serde_json::from_value(value).unwrap()
}

fn who(id: &str, label: &str) -> Cell {
    Cell::Client { id: id.into(), label: label.into() }
}

fn over_300_in_october() -> QuerySpec {
    spec(json!({
        "dataset": "payments",
        "where": [
            { "field": "date", "op": "between", "value": ["2026-10-01", "2026-10-31"] },
            { "field": "client", "op": "not_empty" },
        ],
        "group_by": ["client"],
        "totals": [{ "fn": "sum", "field": "amount", "as": "total" }, { "fn": "count", "as": "payments" }],
        "having": [{ "field": "total", "op": "gt", "value": 300 }],
        "sort": [{ "by": "total", "desc": true }],
    }))
}

#[tokio::test]
async fn the_clients_who_paid_more_than_300_euros_in_a_month() {
    let state = paying_shop().await;
    let table = run(&state.data_dir, &over_300_in_october()).await.unwrap();

    // Martin's 250 € net and Petit's 300 € in October (not over) are out; the walk-in has no
    // name; the removed payment counts for nothing.
    assert_eq!(table.rows, [[who("c-dupont", "Dupont Jean"), Cell::Number(35_000), Cell::Number(2)]]);
    assert_eq!((table.row_count, table.totals.clone()), (1, vec![None, Some(35_000), Some(2)]));
    assert_eq!(
        table.columns.iter().map(|c| (c.name.as_str(), c.label.as_str(), c.kind.as_str())).collect::<Vec<_>>(),
        [("client", "Client", "client"), ("total", "Total (Montant)", "money"), ("payments", "Nombre", "integer")]
    );
    assert_eq!(
        table.description,
        "Paiements · Date du 01/10/2026 au 31/10/2026 · Client renseigné · par Client · Total (Montant) > 300,00 €"
    );
}

#[tokio::test]
async fn sums_cover_every_row_even_those_not_listed() {
    let state = paying_shop().await;
    let table = run(
        &state.data_dir,
        &spec(json!({ "dataset": "payments", "columns": ["date", "amount", "method"], "limit": 2 })),
    )
    .await
    .unwrap();
    assert_eq!(table.rows.len(), 2);
    assert_eq!(table.rows[0], [Cell::Text("2026-10-20".into()), Cell::Number(15_000), Cell::Text("Carte".into())]);
    assert_eq!((table.row_count, table.totals[1]), (7, Some(220_000)));
}

#[tokio::test]
async fn a_name_is_searched_and_months_are_grouped() {
    let state = paying_shop().await;
    let table = run(
        &state.data_dir,
        &spec(json!({
            "dataset": "payments",
            "where": [{ "field": "client", "op": "contains", "value": "pet" }],
            "group_by": ["date:month"],
            "totals": [{ "fn": "sum", "field": "amount", "as": "total" }],
        })),
    )
    .await
    .unwrap();
    assert_eq!(
        table.rows,
        [
            [Cell::Text("2026-09".into()), Cell::Number(90_000)],
            [Cell::Text("2026-10".into()), Cell::Number(30_000)],
        ]
    );
    assert_eq!(table.columns[0].name, "date_month");
}

#[tokio::test]
async fn what_the_model_writes_never_becomes_sql() {
    let state = paying_shop().await;
    // A value that would end the statement is only a value.
    let table = run(
        &state.data_dir,
        &spec(json!({ "dataset": "clients", "where": [{ "field": "client", "op": "contains", "value": "x' OR '1'='1" }] })),
    )
    .await
    .unwrap();
    assert!(table.rows.is_empty());

    for (wanted, reason) in [
        (json!({ "dataset": "local_accounts" }), "Jeu de données inconnu"),
        (json!({ "dataset": "clients", "columns": ["password_hash"] }), "Champ inconnu"),
        (json!({ "dataset": "clients", "columns": ["client"], "sort": [{ "by": "1; DROP TABLE clients" }] }), "Tri sur"),
        (json!({ "dataset": "payments", "totals": [{ "fn": "count", "as": "x FROM users" }] }), "Le nom d'un total"),
        (json!({ "dataset": "payments", "where": [{ "field": "date", "op": "eq", "value": "hier" }] }), "Date attendue"),
        (json!({ "dataset": "payments", "where": [{ "field": "method", "op": "eq", "value": "bitcoin" }] }), "Valeur inconnue"),
        (json!({ "dataset": "clients", "having": [{ "field": "client", "op": "gt", "value": 1 }] }), "`having`"),
    ] {
        let refused = run(&state.data_dir, &spec(wanted.clone())).await.unwrap_err();
        assert!(refused.0.contains(reason), "{wanted}: {}", refused.0);
    }
    assert!(serde_json::from_value::<QuerySpec>(json!({ "dataset": "clients", "sql": "DELETE" })).is_err());
}

#[tokio::test]
async fn every_field_and_dataset_answers() {
    let state = paying_shop().await;
    for dataset in catalog::DATASETS {
        let all: Vec<&str> = dataset.fields.iter().map(|f| f.name).collect();
        let listed = spec(json!({ "dataset": dataset.name, "columns": all }));
        run(&state.data_dir, &listed).await.unwrap_or_else(|e| panic!("{}: {}", dataset.name, e.0));
        run(&state.data_dir, &spec(json!({ "dataset": dataset.name }))).await.unwrap();
        for field in dataset.fields {
            let grouped = spec(json!({
                "dataset": dataset.name,
                "group_by": [field.name],
                "totals": [{ "fn": "count", "as": "n" }],
                "sort": [{ "by": field.name }],
            }));
            run(&state.data_dir, &grouped).await.unwrap_or_else(|e| panic!("{}.{}: {}", dataset.name, field.name, e.0));
        }
    }
}

#[tokio::test]
async fn a_client_s_phone_sits_beside_what_they_paid() {
    let state = paying_shop().await;
    let mut wanted = over_300_in_october();
    wanted.group_by.push("client_phone".into());
    wanted.filters.push(Filter { field: "client".into(), op: Op::In, value: json!(["c-dupont", "c-martin"]) });
    let table = run(&state.data_dir, &wanted).await.unwrap();
    assert_eq!(table.rows, [[who("c-dupont", "Dupont Jean"), Cell::Text("06 c-dupont".into()), Cell::Number(35_000), Cell::Number(2)]]);
    assert!(table.description.contains("Client : 2 clients choisis"), "{}", table.description);
    assert!(!table.description.contains("c-dupont"), "{}", table.description);
}

#[test]
fn money_reads_the_french_way() {
    assert_eq!(euros(0), "0,00 €");
    assert_eq!(euros(123_456_789), "1\u{202f}234\u{202f}567,89 €");
    assert_eq!(euros(-5), "-0,05 €");
}
