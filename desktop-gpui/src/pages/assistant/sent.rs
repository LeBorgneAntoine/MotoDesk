//! « Ce qui a été envoyé »: exactly what left the PC to get one answer, readable.

use motodesk_client::assistant::Sent;
use motodesk_ui::gpui::prelude::FluentBuilder as _;
use motodesk_ui::gpui::*;
use motodesk_ui::*;
use serde_json::Value;

/// Each thing sent, under the name of what it is.
pub fn parts(messages: &Value) -> Vec<(String, String)> {
    let text = |message: &Value| message.get("content").and_then(Value::as_str).unwrap_or_default().to_string();
    let mut parts = Vec::new();
    for message in messages.as_array().into_iter().flatten() {
        let heading = match message.get("role").and_then(Value::as_str) {
            Some("system") => "Instructions de Motodesk",
            Some("user") => "Votre message",
            Some("assistant") => "Réponse du modèle",
            Some("tool") => "Données renvoyées au modèle",
            _ => "Autre",
        };
        let content = text(message);
        if !content.is_empty() {
            parts.push((heading.to_string(), content));
        }
        for call in message.get("tool_calls").and_then(Value::as_array).into_iter().flatten() {
            let named = |key: &str| call.pointer(&format!("/function/{key}")).and_then(Value::as_str).unwrap_or_default();
            parts.push((format!("Demande du modèle : {}", named("name")), named("arguments").to_string()));
        }
    }
    parts
}

pub fn open(sent: Sent, window: &mut Window, cx: &mut App) {
    let parts = parts(&sent.messages);
    let cost = sent.cost_usd.map(|cost| format!("Coût facturé par OpenRouter : {}", cost_in_dollars(cost)));
    Modal::new("Ce qui a été envoyé").width(px(680.)).open(
        window,
        cx,
        move |_, cx| {
            let theme = cx.ui();
            let (c, m) = (theme.colors, theme.m);
            element(
                col()
                    .gap(m.space_2)
                    .when_some(cost.clone(), |this, cost| this.child(div().fs(m.fs_sm).text_color(c.text_muted).child(cost)))
                    .child(
                        div().id("assistant-sent").max_h(px(440.)).overflow_y_scroll().child(col().gap(m.space_3).children(parts.iter().map(|(heading, body)| {
                            col()
                                .gap(m.space_1)
                                .child(Heading::new(heading.clone()).size(HeadingSize::Sm).tone(Tone::Muted))
                                .child(div().w_full().p(m.space_2).bg(c.bg_app).border_1().border_color(c.border_subtle).fs(m.fs_xs).child(body.clone()))
                        }))),
                    ),
            )
        },
        |_, _| vec![element(Button::new("assistant-sent-close").label("Fermer").on_click(|_, window, cx| close_modal(window, cx)))],
    );
}

/// What OpenRouter charges is small: « 0,0014 $ ».
pub fn cost_in_dollars(cost: f64) -> String {
    if cost > 0.0 && cost < 0.0001 {
        return "moins de 0,0001 $".to_string();
    }
    format!("{cost:.4} $").replace('.', ",")
}

#[cfg(test)]
mod tests {
    // Not `super::*`: it would bring in GPUI's own `test` attribute in place of Rust's.
    use serde_json::json;

    use super::{cost_in_dollars, parts};

    #[test]
    fn what_was_sent_reads_in_order() {
        let sent = json!([
            { "role": "system", "content": "Consigne" },
            { "role": "user", "content": "Qui ?" },
            { "role": "assistant", "content": null, "tool_calls": [{ "id": "a", "function": { "name": "query", "arguments": "{}" } }] },
            { "role": "tool", "tool_call_id": "a", "content": "{\"row_count\":0}" },
        ]);
        let read: Vec<(String, String)> = parts(&sent);
        let read: Vec<(&str, &str)> = read.iter().map(|(h, b)| (h.as_str(), b.as_str())).collect();
        assert_eq!(
            read,
            [
                ("Instructions de Motodesk", "Consigne"),
                ("Votre message", "Qui ?"),
                ("Demande du modèle : query", "{}"),
                ("Données renvoyées au modèle", "{\"row_count\":0}"),
            ]
        );
    }

    #[test]
    fn a_cost_reads_with_four_decimals() {
        assert_eq!(cost_in_dollars(0.0013924), "0,0014 $");
        assert_eq!(cost_in_dollars(0.00001), "moins de 0,0001 $");
        assert_eq!(cost_in_dollars(0.0), "0,0000 $");
    }
}
