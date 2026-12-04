//! The customer form. The vehicle form is shared with Parc VN/VO: see `pages/vehicle.rs`.
//!
//! A form owns its fields, knows whether they differ from what it started with, and turns
//! them into what the API takes. It is created when its panel opens and dropped when it closes.

use motodesk_client::clients::{ClientDetail, ClientInput, format_client_name};
use motodesk_ui::gpui::*;
use motodesk_ui::*;

use super::ClientsPage;
use crate::format::{cents_to_text, euros_to_cents};

fn field(placeholder: &'static str, value: Option<&str>, window: &mut Window, cx: &mut Context<ClientsPage>) -> TextModel {
    TextModel::builder().placeholder(placeholder).value(value.unwrap_or_default().to_string()).build(window, cx)
}

// ---- client ---------------------------------------------------------------------------------

pub struct ClientForm {
    first_name: TextModel,
    last_name: TextModel,
    phone: TextModel,
    email: TextModel,
    address: TextModel,
    notes: TextModel,
    credit_limit: TextModel,
    pub credit_blocked: bool,
    pub is_company: bool,
    /// A business's registered name: it is saved where a person's last name is.
    company_name: TextModel,
    contact_name: TextModel,
    siren: TextModel,
    vat_number: TextModel,
    pub last_name_missing: bool,
    started_as: ClientInput,
    _subscriptions: Vec<Subscription>,
}

impl ClientForm {
    /// `initial` is the customer being edited; `None` for a new one.
    pub fn new(initial: Option<&ClientDetail>, window: &mut Window, cx: &mut Context<ClientsPage>) -> Self {
        let c = initial.map(|d| &d.client);
        let business = c.filter(|c| c.is_company);
        let person = c.filter(|c| !c.is_company);
        let mut form = Self {
            first_name: field("Jean", person.and_then(|c| c.first_name.as_deref()), window, cx),
            last_name: field("Dupont", person.map(|c| c.last_name.as_str()), window, cx),
            is_company: business.is_some(),
            company_name: field("Transports Dupont SARL", business.map(|c| c.last_name.as_str()), window, cx),
            contact_name: field("Jean Dupont", business.and_then(|c| c.contact_name.as_deref()), window, cx),
            siren: field("123 456 789", business.and_then(|c| c.siren.as_deref()), window, cx),
            vat_number: field("FR12345678901", business.and_then(|c| c.vat_number.as_deref()), window, cx),
            phone: field("06 12 34 56 78", c.and_then(|c| c.phone.as_deref()), window, cx),
            email: field("jean.dupont@example.com", c.and_then(|c| c.email.as_deref()), window, cx),
            address: TextModel::builder()
                .placeholder("Numéro, rue, ville, code postal")
                .value(c.and_then(|c| c.address.clone()).unwrap_or_default())
                .multiline(2)
                .build(window, cx),
            notes: TextModel::builder()
                .placeholder("Préférences, remarques internes…")
                .value(c.and_then(|c| c.notes.clone()).unwrap_or_default())
                .multiline(3)
                .build(window, cx),
            credit_limit: field("Illimité", Some(&cents_to_text(c.and_then(|c| c.credit_limit_cents))), window, cx),
            credit_blocked: c.is_some_and(|c| c.credit_blocked),
            last_name_missing: false,
            started_as: ClientInput::default(),
            _subscriptions: Vec::new(),
        };
        form.started_as = form.input(cx);
        let fields = [
            &form.first_name,
            &form.last_name,
            &form.company_name,
            &form.contact_name,
            &form.siren,
            &form.vat_number,
            &form.phone,
            &form.email,
            &form.address,
            &form.notes,
            &form.credit_limit,
        ];
        form._subscriptions = fields
            .into_iter()
            .map(|model| {
                model.on_event(window, cx, |page, event, window, cx| match event {
                    TextEvent::Changed => page.client_form_changed(cx),
                    TextEvent::Submitted { with_modifier: true } => page.submit_client(window, cx),
                    _ => {}
                })
            })
            .collect();
        form
    }

    /// What the form says of the kind of customer chosen; the other kind's fields are kept on
    /// screen for a change of mind, and not sent.
    pub fn input(&self, cx: &App) -> ClientInput {
        let business = self.is_company;
        let of_business = |model: &TextModel| model.trimmed(cx).filter(|_| business);
        let name = if business { &self.company_name } else { &self.last_name };
        ClientInput {
            first_name: self.first_name.trimmed(cx).filter(|_| !business),
            last_name: name.text(cx).trim().to_string(),
            is_company: business,
            contact_name: of_business(&self.contact_name),
            siren: of_business(&self.siren),
            vat_number: of_business(&self.vat_number),
            phone: self.phone.trimmed(cx),
            email: self.email.trimmed(cx),
            address: self.address.trimmed(cx),
            notes: self.notes.trimmed(cx),
            credit_limit_cents: euros_to_cents(&self.credit_limit.text(cx)),
            credit_blocked: Some(self.credit_blocked),
        }
    }

    pub fn is_dirty(&self, cx: &App) -> bool {
        self.input(cx) != self.started_as
    }

    /// Choose the kind of customer. A name already typed follows: a business entered before
    /// this choice existed is not typed again.
    pub fn set_company(&mut self, on: bool, window: &mut Window, cx: &mut App) {
        self.is_company = on;
        self.last_name_missing = false;
        let (empty, typed) = if on {
            let first = self.first_name.trimmed(cx);
            (&self.company_name, format_client_name(first.as_deref(), self.last_name.text(cx).trim()))
        } else {
            (&self.last_name, self.company_name.text(cx).trim().to_string())
        };
        if empty.trimmed(cx).is_none() && !typed.trim().is_empty() {
            empty.set_text(typed.trim().to_string(), window, cx);
        }
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        let first = if self.is_company { &self.company_name } else { &self.first_name };
        first.focus(window, cx);
    }

    pub fn render(&self, error: Option<SharedString>, cx: &mut Context<ClientsPage>) -> Div {
        let m = cx.ui().m;
        let page = cx.entity();
        let pair = |a: FormField, b: FormField| row().gap(m.space_3).items_start().child(div().flex_1().child(a)).child(div().flex_1().child(b));
        let kind = page.clone();
        let named = |label: &'static str, missing: &'static str, model: &TextModel| {
            FormField::new(label)
                .required()
                .error(self.last_name_missing.then_some(missing))
                .child(Input::new(model).invalid(self.last_name_missing))
        };
        let identity = if self.is_company {
            col()
                .gap(m.space_4)
                .child(named("Raison sociale", "La raison sociale est obligatoire.", &self.company_name))
                .child(pair(
                    FormField::new("SIREN ou SIRET").child(Input::new(&self.siren)),
                    FormField::new("N° TVA intracommunautaire").child(Input::new(&self.vat_number)),
                ))
                .child(FormField::new("Contact").hint("La personne à joindre.").child(Input::new(&self.contact_name)))
        } else {
            col().child(pair(
                FormField::new("Prénom").child(Input::new(&self.first_name)),
                named("Nom", "Le nom est obligatoire.", &self.last_name),
            ))
        };
        col()
            .gap(m.space_4)
            .children(error.map(|e| Alert::danger().child(e)))
            .child(Checkbox::new("client-company", self.is_company).label("Client professionnel").on_change(move |on, window, cx| {
                kind.update(cx, |page, cx| {
                    if let Some(form) = page.client_form.as_mut() {
                        form.set_company(on, window, cx);
                    }
                    page.client_form_changed(cx);
                })
            }))
            .child(identity)
            .child(pair(
                FormField::new("Téléphone").child(Input::new(&self.phone)),
                FormField::new("Courriel").child(Input::new(&self.email)),
            ))
            .child(FormField::new("Adresse").child(Textarea::new(&self.address)))
            .child(FormField::new("Notes").hint("Visible uniquement par l'équipe.").child(Textarea::new(&self.notes)))
            .child(pair(
                FormField::new("Plafond d'encours TTC (€)").hint("Vide = illimité.").child(Input::new(&self.credit_limit)),
                FormField::new("Compte").hint("Refuse toute nouvelle facture ou vente à ce client.").child(
                    Checkbox::new("credit-blocked", self.credit_blocked).label("Bloquer l'encours").on_change(
                        move |on, _, cx| {
                            page.update(cx, |page, cx| {
                                if let Some(form) = page.client_form.as_mut() {
                                    form.credit_blocked = on;
                                }
                                page.client_form_changed(cx);
                            })
                        },
                    ),
                ),
            ))
    }
}
