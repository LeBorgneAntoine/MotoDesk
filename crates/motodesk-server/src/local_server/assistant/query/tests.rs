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
    Cell::Record { id: id.into(), label: label.into() }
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
async fn a_name_is_found_whichever_way_round_it_is_written() {
    let state = paying_shop().await;
    for typed in ["Dupont Jean", "jean dupont", "  Dup  Je "] {
        let wanted = spec(json!({ "dataset": "clients", "columns": ["client"], "where": [{ "field": "client", "op": "contains", "value": typed }] }));
        let table = run(&state.data_dir, &wanted).await.unwrap();
        assert_eq!(table.rows, [[who("c-dupont", "Dupont Jean")]], "{typed:?}");
    }
    let none = spec(json!({ "dataset": "clients", "columns": ["client"], "where": [{ "field": "client", "op": "contains", "value": "Jean Martin" }] }));
    assert!(run(&state.data_dir, &none).await.unwrap().rows.is_empty(), "every word must be there");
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
    assert!(table.description.contains("Client : 2 choisis"), "{}", table.description);
    assert!(!table.description.contains("c-dupont"), "{}", table.description);
}

#[tokio::test]
async fn stock_is_given_in_units_and_a_record_is_found_by_its_name() {
    let state = shop().await;
    run_sql(
        &state,
        "INSERT INTO products (id, name, sku, unit, selling_price_ttc_cents, purchase_price_ht_cents, stock_milli, low_stock_threshold, created_at, updated_at)
         VALUES ('pr1', 'Huile 10W40', 'MOT-1', 'liter', 1499, 800, 1500, 2, '2026-01-01', '2026-01-01')",
    )
    .await;
    let table = run(
        &state.data_dir,
        &spec(json!({
            "dataset": "products",
            "where": [{ "field": "product", "op": "eq", "value": "Huile 10W40" }, { "field": "stock", "op": "lt", "value": 2 }],
            "columns": ["product", "stock", "low_stock", "stock_value"],
        })),
    )
    .await
    .unwrap();
    assert_eq!(table.rows, [[who("pr1", "Huile 10W40"), Cell::Number(1500), Cell::Number(1), Cell::Number(1200)]]);
    assert_eq!(table.columns[0].kind, "product");
    assert_eq!(table.totals, [None, Some(1500), None, Some(1200)]);
    // A price of one thing does not add up.
    let prices = run(&state.data_dir, &spec(json!({ "dataset": "products", "columns": ["product", "selling_price"] }))).await.unwrap();
    assert_eq!((prices.columns[1].kind.as_str(), prices.totals[1]), ("money", None));
    assert!(table.description.contains("Article : « Huile 10W40 » · Stock < "), "{}", table.description);
}

#[tokio::test]
async fn files_kept_to_administrators_do_not_exist_for_the_assistant() {
    let state = shop().await;
    for sql in [
        "INSERT INTO shared_folders (id, parent_id, name, visibility, created_at, updated_at) VALUES ('open', NULL, 'Photos', 'everyone', 'x', 'x')",
        "INSERT INTO shared_folders (id, parent_id, name, visibility, created_at, updated_at) VALUES ('closed', NULL, 'Direction', 'admins', 'x', 'x')",
        "INSERT INTO shared_folders (id, parent_id, name, visibility, created_at, updated_at) VALUES ('below', 'closed', 'Salaires', 'everyone', 'x', 'x')",
    ] {
        run_sql(&state, sql).await;
    }
    for (id, folder, ready) in [("f1", "open", "ready"), ("f2", "closed", "ready"), ("f3", "below", "ready"), ("f4", "open", "uploading")] {
        run_sql(
            &state,
            &format!(
                "INSERT INTO shared_files (id, folder_id, name, mime, size_bytes, chunk_count, content_id, wrapped_key, state, created_at, updated_at)
                 VALUES ('{id}', '{folder}', '{id}.jpg', 'image/jpeg', 10, 1, '{id}', x'00', '{ready}', '2026-10-01', '2026-10-01')"
            ),
        )
        .await;
    }
    let table = run(&state.data_dir, &spec(json!({ "dataset": "shared_files", "columns": ["file"] }))).await.unwrap();
    assert_eq!(table.rows, [[who("f1", "f1.jpg")]]);
}

#[tokio::test]
async fn a_file_gets_every_row_unless_the_question_asked_for_the_first_ones() {
    let state = shop().await;
    for i in 0..230 {
        client(&state, &format!("c{i}"), "Ana", &format!("Nom{i:03}")).await;
    }
    let all = spec(json!({ "dataset": "clients", "columns": ["client"] }));
    assert_eq!(run(&state.data_dir, &all).await.unwrap().rows.len(), 200);
    let whole = run_whole(&state.data_dir, &all).await.unwrap();
    assert_eq!((whole.rows.len(), whole.row_count), (230, 230));
    let first = spec(json!({ "dataset": "clients", "columns": ["client"], "limit": 5 }));
    assert_eq!(run_whole(&state.data_dir, &first).await.unwrap().rows.len(), 5);
}

#[tokio::test]
async fn a_plain_count_is_answered_however_it_is_written() {
    let state = paying_shop().await;
    for totals in [
        json!([{ "fn": "count", "name": "nombre" }]),
        json!([{ "fn": "count", "as": "nombre" }]),
        json!([{ "fn": "count" }]),
        json!([{ "fn": "COUNT", "field": "*" }]),
        json!([{ "fn": "count", "field": "id", "name": "" }]),
    ] {
        let table = run(&state.data_dir, &spec(json!({ "dataset": "clients", "totals": totals.clone() }))).await.unwrap();
        assert_eq!(table.rows, [[Cell::Number(3)]], "{totals}");
    }
    // Two totals left unnamed do not take the same name.
    let two = spec(json!({ "dataset": "payments", "totals": [{ "fn": "sum", "field": "amount" }, { "fn": "total", "field": "amount" }, { "fn": "avg", "field": "amount" }] }));
    let table = run(&state.data_dir, &two).await.unwrap();
    assert_eq!(table.columns.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["total", "total_2", "moyenne"]);
    let symbols = spec(json!({ "dataset": "payments", "columns": ["amount"], "where": [{ "field": "amount", "op": ">=", "value": 500 }] }));
    assert_eq!(run(&state.data_dir, &symbols).await.unwrap().row_count, 2);
}

#[test]
fn money_reads_the_french_way() {
    assert_eq!(euros(0), "0,00 €");
    assert_eq!(euros(123_456_789), "1\u{202f}234\u{202f}567,89 €");
    assert_eq!(euros(-5), "-0,05 €");
}

#[tokio::test]
async fn vehicles_are_asked_about_by_the_shops_own_categories() {
    let state = shop().await;
    // « moto » was renamed, and « quad » added.
    crate::local_server::test_support::sort_vehicles_into(&state, &[("moto", "Deux-roues"), ("quad", "Quad")]).await;
    for (id, kind, make) in [("v1", "moto", "Honda"), ("v2", "quad", "CFMoto")] {
        run_sql(
            &state,
            &format!(
                "INSERT INTO vehicles (id, vehicle_type, make, model, is_stock, created_at, updated_at)
                 VALUES ('{id}', '{kind}', '{make}', 'X', 1, '2026-01-01', '2026-01-01')"
            ),
        )
        .await;
    }
    let text = |value: &str| Cell::Text(value.into());

    // By name or by key, and read back by name.
    for word in ["Deux-roues", "deux-roues", "moto"] {
        let wanted = spec(json!({ "dataset": "vehicles", "columns": ["type", "make"], "where": [{ "field": "type", "op": "eq", "value": word }] }));
        let table = run(&state.data_dir, &wanted).await.unwrap();
        assert_eq!(table.rows, [[text("Deux-roues"), text("Honda")]], "{word}");
        assert!(table.description.contains("Type : Deux-roues"), "{}", table.description);
    }
    let counted = spec(json!({ "dataset": "vehicles", "group_by": ["type"], "totals": [{ "fn": "count" }] }));
    let table = run(&state.data_dir, &counted).await.unwrap();
    assert_eq!(table.rows, [[text("Deux-roues"), Cell::Number(1)], [text("Quad"), Cell::Number(1)]]);

    let gone = spec(json!({ "dataset": "vehicles", "where": [{ "field": "type", "op": "eq", "value": "Vélo" }] }));
    let refused = run(&state.data_dir, &gone).await.unwrap_err();
    assert!(refused.0.contains("moto « Deux-roues »|quad « Quad »"), "{}", refused.0);
}
