use super::*;
use vorkspace_core::analytics::PRICE_URL;

fn rate(v: f64) -> String {
    format!(
        "${}",
        format!("{v:.4}")
            .trim_end_matches('0')
            .trim_end_matches('.')
    )
}

impl Shell {
    pub(super) fn price_list(&self, compact: bool, cx: &mut Context<Self>) -> Div {
        let a = &self.pages.analytics;
        let Some(source) = &a.prices else {
            return quiet("Waiting for model pricing…");
        };
        let book = &source.book;
        let header = row()
            .justify_between()
            .flex_wrap()
            .child(
                stack(4.)
                    .child(title("Standard API rates"))
                    .child(quiet(format!(
                        "USD per million tokens · {} · {}",
                        book.as_of,
                        if source.updated.is_some() {
                            "GitHub"
                        } else {
                            "Included with Vorkspace"
                        }
                    ))),
            )
            .child(
                secondary_button(
                    "sync-prices",
                    "Refresh prices from GitHub",
                    false,
                    a.pricing_busy,
                )
                .debug_selector(|| "sync-prices".into())
                .child(if a.pricing_busy {
                    "Updating…"
                } else {
                    "Refresh prices"
                })
                .on_click(cx.listener(|this, _, _, cx| this.sync_prices(true, cx))),
            );
        let source_link = link("github-price-source", "Open model pricing file on GitHub")
            .child(icon("chart-square", 15.))
            .child(
                div()
                    .min_w_0()
                    .child("vrnrn/vorkspace · vorkspacev2 · pricing/models.json"),
            )
            .on_click(|_, _, cx| cx.open_url(PRICE_URL));
        let intro = card()
            .gap_2()
            .child(header)
            .child(source_link)
            .child(quiet(
                "Vorkspace checks daily and keeps the last valid file. New rates also update past estimates.",
            ))
            .when_some(a.price_message.clone(), |d, text| d.child(quiet(text)))
            .child(quiet(
                "Cache writes use the short rate unless a longer lifetime was reported. Estimates exclude tool fees, taxes and plan discounts.",
            ));
        let rows = book.models.iter().map(|(id, model)| {
            let keys = model.write_keys();
            let rates = |r: &vorkspace_core::analytics::Rates| {
                row().flex_wrap().gap(px(12.)).children(
                    [
                        ("Input".to_owned(), r.input),
                        ("Cache read".to_owned(), r.cached_input),
                        (format!("Write · {}", keys[0]), r.cache_write[keys[0]]),
                        (format!("Write · {}", keys[1]), r.cache_write[keys[1]]),
                        ("Output".to_owned(), r.output),
                    ]
                    .into_iter()
                    .map(|(label, value)| {
                        stack(1.)
                            .min_w(px(78.))
                            .flex_1()
                            .child(quiet(label))
                            .child(rate(value))
                    }),
                )
            };
            let provider = if model.provider == "openai" {
                "codex"
            } else {
                "claude"
            };
            let label = stack(3.)
                .min_w_0()
                .when(!compact, |d| d.w(px(209.)).flex_shrink_0())
                .child(
                    row()
                        .child(provider_icon(provider, 16.))
                        .child(div().min_w_0().truncate().child(model.name.clone())),
                )
                .child(quiet(id.clone()).truncate());
            let values = stack(9.)
                .when(!compact, |d| d.flex_1())
                .child(rates(&model.rates))
                .when_some(model.long_context.as_ref(), |d, tier| {
                    d.child(quiet(format!(
                        "Above {} input tokens per request",
                        num(tier.above_input_tokens)
                    )))
                    .child(rates(&tier.rates))
                });
            div()
                .flex()
                .when(compact, |d| d.flex_col())
                .gap_3()
                .py_3()
                .text_size(px(13.))
                .border_b_1()
                .border_color(content(0.07))
                .child(label)
                .child(values)
        });
        stack(14.)
            .debug_selector(|| "model-prices".into())
            .child(intro)
            .child(card().child(title("Models")).children(rows))
    }
}
