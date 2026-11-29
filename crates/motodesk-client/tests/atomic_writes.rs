//! A record and its announcement to the other PCs are saved together, or not at all.
//!
//! Announcing used to come after the record was saved. When it failed (a full disk, a database
//! held by an exchange) the screen said "failed" for something that was saved: it was saved
//! again by whoever believed it, and the other PCs never received it.

use motodesk_client::clients::{self, ClientInput, VehicleInput, VehicleSellInput};
use motodesk_client::local_account::{self, SetupPayload};
use motodesk_client::pos::{self, Checkout, PosDocument, PosPayment};
use motodesk_client::products::{self, CategoryInput, ProductInput, VariantInput};
use motodesk_client::sales::{self, DraftStatus, PaymentInput, SaleInput, SaleLineInput};
use motodesk_client::stock::{self, MovementInput, MovementKind, SupplierInput};
use motodesk_client::templates::{self, TemplateInput, TemplateKind};
use motodesk_client::workshop::{self, NewOrder, OrderEdit, Step, WorkshopLineInput};
use motodesk_client::{ApiResult, Client, Cloud, Local, TokenStore, settings};
use motodesk_server::local_server::state::SharedState;
use motodesk_server::local_server::{loopback_api, test_support};

/// Everything the writes below act on. The ones to be deleted are their own, so that the rest
/// stays there to be edited.
struct Shop {
    client: String,
    client_to_delete: String,
    vehicle: String,
    vehicle_to_delete: String,
    bike_for_sale: String,
    category: String,
    category_to_delete: String,
    product: String,
    product_to_delete: String,
    supplier: String,
    template: String,
    template_to_delete: String,
    sale: String,
    sale_to_delete: String,
    quote_to_issue: String,
    quote_to_convert: String,
    quote_for_atelier: String,
    order: String,
    order_to_invoice: String,
    order_to_delete: String,
    /// A draft that moves stock and hands a stock bike to its buyer once sealed.
    sale_to_validate: String,
    /// The draft invoice of a repair order: sealing it marks the order billed.
    order_invoice: String,
    sale_to_credit: String,
    sale_to_pay: String,
    sale_to_reprint: String,
    payment_to_reverse: String,
}

fn customer(name: &str) -> ClientInput {
    ClientInput { last_name: name.into(), ..Default::default() }
}

fn bike(model: &str) -> VehicleInput {
    VehicleInput { make: "Honda".into(), model: model.into(), selling_price_ttc_cents: Some(500_000), ..Default::default() }
}

fn product(name: &str) -> ProductInput {
    ProductInput { name: name.into(), is_active: true, ..Default::default() }
}

fn line() -> SaleLineInput {
    SaleLineInput { label: Some("Révision".into()), quantity_milli: 1_000, unit_price_ht_cents: 5_000, vat_rate_bp: 2000, ..Default::default() }
}

fn document(status: DraftStatus) -> SaleInput {
    SaleInput { status, lines: vec![line()], ..Default::default() }
}

fn template(name: &str) -> TemplateInput {
    TemplateInput { name: name.into(), kind: TemplateKind::Facture, page_size: None, orientation: None, schema: Default::default(), is_default: None, is_archived: None }
}

fn order(label: &str) -> NewOrder {
    NewOrder { label: label.into(), client_id: None, promised_at: None, notes: None, status: Step::default() }
}

async fn open() -> (Client, SharedState) {
    let state = test_support::shop().await;
    let token = state.local_token.clone();
    let store = TokenStore::in_dir(&state.data_dir);
    let api = Client::new(Local::new(loopback_api(state.clone()), &token), Cloud::new("http://127.0.0.1:9"), store);
    // Settings are an administrator's to write.
    let password = "mot de passe admin".to_string();
    let session = local_account::setup(
        &api,
        &SetupPayload { username: "camille".into(), password: password.clone(), confirm: password, force: true },
    )
    .await
    .unwrap();
    api.set_tokens(Some(session.bundle));
    (api, state)
}

async fn furnish(api: &Client) -> Shop {
    let client = clients::create(api, &customer("Martin")).await.unwrap().id;
    let client_to_delete = clients::create(api, &customer("Dubois")).await.unwrap().id;
    clients::create_vehicle(api, &client_to_delete, &bike("à détacher")).await.unwrap();
    let vehicle = clients::create_vehicle(api, &client, &bike("CB 500")).await.unwrap().id;
    let vehicle_to_delete = clients::create_vehicle(api, &client, &bike("à supprimer")).await.unwrap().id;
    let bike_for_sale = clients::create_stock_vehicle(api, &bike("à vendre")).await.unwrap().id;
    let category = products::create_category(api, &CategoryInput { name: "Freinage".into(), ..Default::default() }).await.unwrap().id;
    let category_to_delete = products::create_category(api, &CategoryInput { name: "À retirer".into(), ..Default::default() }).await.unwrap().id;
    let product_id = products::create(api, &product("Plaquettes")).await.unwrap().id;
    let product_to_delete = products::create(api, &product("Câble")).await.unwrap().id;
    let supplier = stock::create_supplier(api, &SupplierInput { name: "Brembo".into(), ..Default::default() }).await.unwrap().id;
    let template_id = templates::create(api, &template("Facture A")).await.unwrap().id;
    let template_to_delete = templates::create(api, &template("Facture B")).await.unwrap().id;
    let sale = sales::create(api, &document(DraftStatus::Draft)).await.unwrap().id;
    let sale_to_delete = sales::create(api, &document(DraftStatus::Draft)).await.unwrap().id;
    let quote_to_issue = sales::create(api, &document(DraftStatus::Quote)).await.unwrap().id;
    let quote_to_convert = sales::create(api, &document(DraftStatus::Quote)).await.unwrap().id;
    sales::issue_quote(api, &quote_to_convert).await.unwrap();
    let quote_for_atelier = sales::create(api, &document(DraftStatus::Quote)).await.unwrap().id;
    sales::issue_quote(api, &quote_for_atelier).await.unwrap();
    let order_id = workshop::create(api, &order("Vidange")).await.unwrap().id;
    let order_to_invoice = workshop::create(api, &order("Pneus")).await.unwrap().id;
    workshop::update(api, &order_to_invoice, &edit("Pneus")).await.unwrap();
    let order_to_delete = workshop::create(api, &order("Annulé")).await.unwrap().id;
    settings::set(api, "contact.city", &serde_json::json!("Rennes")).await.unwrap();

    let bike_to_invoice = clients::create_stock_vehicle(api, &bike("à facturer")).await.unwrap().id;
    let sale_to_validate = sales::create(
        api,
        &SaleInput {
            client_id: Some(client.clone()),
            vehicle_id: Some(bike_to_invoice),
            lines: vec![shelf_line(&product_id)],
            ..document(DraftStatus::Draft)
        },
    )
    .await
    .unwrap()
    .id;
    let order_billed = workshop::create(api, &order("Chaîne")).await.unwrap().id;
    workshop::update(api, &order_billed, &edit("Chaîne")).await.unwrap();
    let order_invoice = workshop::invoice(api, &order_billed).await.unwrap().id;
    let sale_to_credit = sealed(api, &product_id).await;
    let sale_to_pay = sealed(api, &product_id).await;
    let sale_to_reprint = sealed(api, &product_id).await;
    let paid = sealed(api, &product_id).await;
    let payment_to_reverse = sales::add_payment(api, &paid, &money(1_000)).await.unwrap().id;
    Shop {
        client,
        client_to_delete,
        vehicle,
        vehicle_to_delete,
        bike_for_sale,
        category,
        category_to_delete,
        product: product_id,
        product_to_delete,
        supplier,
        template: template_id,
        template_to_delete,
        sale,
        sale_to_delete,
        quote_to_issue,
        quote_to_convert,
        quote_for_atelier,
        order: order_id,
        order_to_invoice,
        order_to_delete,
        sale_to_validate,
        order_invoice,
        sale_to_credit,
        sale_to_pay,
        sale_to_reprint,
        payment_to_reverse,
    }
}

/// What the shop sells from its shelves: selling it moves its stock.
fn shelf_line(product: &str) -> SaleLineInput {
    SaleLineInput { product_id: Some(product.to_string()), ..line() }
}

fn money(amount_cents: i64) -> PaymentInput {
    PaymentInput { amount_cents, method: "cash".into(), ..Default::default() }
}

/// An invoice already sealed, to be paid, credited or printed.
async fn sealed(api: &Client, product: &str) -> String {
    let id = sales::create(api, &SaleInput { lines: vec![shelf_line(product)], ..document(DraftStatus::Draft) }).await.unwrap().id;
    sales::validate(api, &id).await.unwrap();
    id
}

fn edit(label: &str) -> OrderEdit {
    OrderEdit {
        label: label.into(),
        client_id: None,
        vehicle_id: None,
        assigned_to: None,
        mileage: None,
        fuel_level: None,
        promised_at: None,
        notes: None,
        lines: vec![WorkshopLineInput { label: Some("Main d'œuvre".into()), quantity_milli: 1_000, unit_price_ht_cents: 6_000, vat_rate_bp: 2000, ..Default::default() }],
    }
}

/// The writes, the ones that take something away last.
const WRITES: &[&str] = &[
    "supplier.create", "stock.receive",
    "client.create", "client.update",
    "vehicle.create", "vehicle.update", "bike.create",
    "category.create", "category.update",
    "product.create", "product.update", "product.variant",
    "setting.set", "setting.bulk",
    "template.create", "template.update", "template.duplicate", "template.default",
    "sale.create", "sale.update", "quote.issue", "quote.convert",
    "order.create", "order.update", "order.step", "order.from_quote", "order.invoice",
    "bike.sell",
    "sale.validate", "order.bill_seal", "sale.pay", "payment.reverse", "sale.credit_note", "sale.reprint",
    "till.open", "till.checkout", "till.drawer", "till.close",
    "setting.reset", "client.delete", "vehicle.delete", "category.delete", "product.delete",
    "template.delete", "sale.delete", "order.delete",
];

async fn write(api: &Client, shop: &Shop, which: &str) -> ApiResult<()> {
    match which {
        "supplier.create" => stock::create_supplier(api, &SupplierInput { name: "NGK".into(), ..Default::default() }).await.map(drop),
        "stock.receive" => stock::create_movement(api, &MovementInput { product_id: shop.product.clone(), supplier_id: Some(shop.supplier.clone()), kind: MovementKind::Reception, quantity_milli: 5_000, unit_cost_ht_cents: None, reason: None }).await.map(drop),
        "client.create" => clients::create(api, &customer("Moreau")).await.map(drop),
        "client.update" => clients::update(api, &shop.client, &customer("Martin-Petit")).await.map(drop),
        "vehicle.create" => clients::create_vehicle(api, &shop.client, &bike("MT-07")).await.map(drop),
        "vehicle.update" => clients::update_vehicle(api, &shop.vehicle, &bike("CB 500 F")).await.map(drop),
        "bike.create" => clients::create_stock_vehicle(api, &bike("Z650")).await.map(drop),
        "category.create" => products::create_category(api, &CategoryInput { name: "Pneus".into(), ..Default::default() }).await.map(drop),
        "category.update" => products::update_category(api, &shop.category, &CategoryInput { name: "Freins".into(), ..Default::default() }).await.map(drop),
        "product.create" => products::create(api, &product("Huile")).await.map(drop),
        "product.update" => products::update(api, &shop.product, &product("Plaquettes avant")).await.map(drop),
        "product.variant" => products::create_variant(api, &shop.product, &VariantInput { attrs: vec![products::VariantAttr { name: "taille".into(), value: "M".into() }], ..Default::default() }).await.map(drop),
        "setting.set" => settings::set(api, "contact.city", &serde_json::json!("Brest")).await.map(drop),
        "setting.bulk" => settings::set_bulk(api, &[("contact.postal_code".to_string(), serde_json::json!("29200"))].into_iter().collect()).await.map(drop),
        "setting.reset" => settings::reset(api, "contact.city").await.map(drop),
        "template.create" => templates::create(api, &template("Facture C")).await.map(drop),
        "template.update" => templates::update(api, &shop.template, &template("Facture A2")).await.map(drop),
        "template.duplicate" => templates::duplicate(api, &shop.template).await.map(drop),
        "template.default" => templates::set_default(api, &shop.template).await.map(drop),
        "template.delete" => templates::delete(api, &shop.template_to_delete).await.map(drop),
        "sale.create" => sales::create(api, &document(DraftStatus::Draft)).await.map(drop),
        "sale.update" => sales::update(api, &shop.sale, &SaleInput { notes: Some("à rappeler".into()), ..document(DraftStatus::Draft) }).await.map(drop),
        "sale.delete" => sales::delete(api, &shop.sale_to_delete).await.map(drop),
        "quote.issue" => sales::issue_quote(api, &shop.quote_to_issue).await.map(drop),
        "quote.convert" => sales::convert_quote(api, &shop.quote_to_convert).await.map(drop),
        "order.create" => workshop::create(api, &order("Freins")).await.map(drop),
        "order.update" => workshop::update(api, &shop.order, &edit("Vidange complète")).await.map(drop),
        "order.step" => workshop::set_step(api, &shop.order, Step::InProgress).await.map(drop),
        "order.from_quote" => workshop::create_order_from_quote(api, &shop.quote_for_atelier).await.map(drop),
        "order.invoice" => workshop::invoice(api, &shop.order_to_invoice).await.map(drop),
        "order.delete" => workshop::delete(api, &shop.order_to_delete).await.map(drop),
        "bike.sell" => clients::sell_stock_vehicle(api, &shop.bike_for_sale, &VehicleSellInput { client_id: shop.client.clone(), reprise: Some(clients::Reprise { make: "Yamaha".into(), model: "XT".into(), purchase_price_ht_cents: 100_000, ..Default::default() }) }).await.map(drop),
        "client.delete" => clients::delete(api, &shop.client_to_delete).await.map(drop),
        "vehicle.delete" => clients::delete_vehicle(api, &shop.vehicle_to_delete).await.map(drop),
        "category.delete" => products::delete_category(api, &shop.category_to_delete).await.map(drop),
        "product.delete" => products::delete(api, &shop.product_to_delete).await.map(drop),
        "sale.validate" => sales::validate(api, &shop.sale_to_validate).await.map(drop),
        "order.bill_seal" => sales::validate(api, &shop.order_invoice).await.map(drop),
        "sale.pay" => sales::add_payment(api, &shop.sale_to_pay, &money(1_000)).await.map(drop),
        "payment.reverse" => sales::reverse_payment(api, &shop.payment_to_reverse).await.map(drop),
        "sale.credit_note" => sales::create_credit_note(api, &shop.sale_to_credit).await.map(drop),
        "sale.reprint" => sales::log_reprint(api, &shop.sale_to_reprint).await.map(drop),
        "till.open" => pos::open_session(api, 10_000).await.map(drop),
        "till.checkout" => pos::checkout(api, &Checkout { client_id: None, kind: PosDocument::Receipt, lines: vec![shelf_line(&shop.product)], payments: vec![PosPayment { amount_cents: 100_000, method: "cash", ..Default::default() }] }).await.map(drop),
        "till.drawer" => pos::open_drawer(api).await,
        "till.close" => pos::close_session(api, 10_000, false).await.map(drop),
        other => panic!("no such write: {other}"),
    }
}

#[tokio::test]
async fn a_write_that_cannot_be_announced_saves_nothing_and_says_so() {
    let (api, state) = open().await;
    let shop = furnish(&api).await;
    test_support::break_announcements(&state).await;

    let mut wrong = Vec::new();
    for which in WRITES {
        let before = test_support::records(&state).await;
        let answered_ok = write(&api, &shop, which).await.is_ok();
        let saved = test_support::records(&state).await != before;
        match (answered_ok, saved) {
            (false, false) => {}
            (false, true) => wrong.push(format!("{which}: saved, answered as failed")),
            (true, true) => wrong.push(format!("{which}: saved, never announced")),
            (true, false) => wrong.push(format!("{which}: nothing saved, answered as done")),
        }
    }
    assert!(wrong.is_empty(), "{} writes:\n{}", wrong.len(), wrong.join("\n"));
}

#[tokio::test]
async fn every_write_is_saved_and_announced() {
    let (api, state) = open().await;
    let shop = furnish(&api).await;
    // Announcing broken then mended changes nothing to what follows.
    test_support::break_announcements(&state).await;
    test_support::mend_announcements(&state).await;
    for which in WRITES {
        let (records, announced) = (test_support::records(&state).await, test_support::announcements(&state).await);
        if let Err(error) = write(&api, &shop, which).await {
            panic!("{which}: {error:?}");
        }
        assert_ne!(test_support::records(&state).await, records, "{which} saved nothing");
        assert!(test_support::announcements(&state).await > announced, "{which} was not announced");
    }
}
