use super::*;
use vorkspace_core::analytics::PRICE_URL;

// A definite height avoids repeatedly measuring every label while the
// row wraps. The label occupies 18 px and the value uses the 20 px card line.
const CELL_HEIGHT: f32 = 18. + 1. + 20.;
const RATE_GAP: f32 = 8.;

fn stack_cache_writes(inner: f32) -> bool {
    // Keep both cache-write durations together. Even the narrowest
    // supported window can show the three basic rates on one line.
    page::card_content_width(inner) < 5. * 80. + 4. * RATE_GAP
}

pub(super) fn rate(v: f64) -> String {
    if v > 0. && v < 0.0001 {
        return "<$0.0001".into();
    }
    let mut text = format!("${v:.4}");
    text.truncate(text.trim_end_matches('0').trim_end_matches('.').len());
    text
}

impl Shell {
    pub(super) fn price_list(&self, width: f32, cx: &mut Context<Self>) -> Div {
        // Move model names above their rates before the last rate wraps.
        let inner = page::inner_width(width);
        let compact = inner < page::SPLIT_WIDTH;
        let stacked = stack_cache_writes(inner);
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
                row()
                    .w_full()
                    .when(stacked, |d| d.grid().grid_cols(3))
                    .gap(px(RATE_GAP))
                    .children(
                        [
                            ("Input".to_owned(), Some(r.input)),
                            ("Output".to_owned(), Some(r.output)),
                            ("Cache read".to_owned(), Some(r.cached_input)),
                            (
                                format!("Write · {}", keys[0]),
                                r.cache_write.get(keys[0]).copied(),
                            ),
                            (
                                format!("Write · {}", keys[1]),
                                r.cache_write.get(keys[1]).copied(),
                            ),
                        ]
                        .into_iter()
                        .map(|(label, value)| {
                            stack(1.)
                                .h(px(CELL_HEIGHT))
                                .whitespace_nowrap()
                                .flex_1()
                                .child(quiet(label))
                                .child(value.map(rate).unwrap_or_else(|| "—".into()))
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
                        format_token_total(tier.above_input_tokens)
                    )))
                    .child(rates(&tier.rates))
                });
            div()
                .flex()
                .when(compact, |d| d.flex_col())
                .gap_3()
                .w_full()
                .flex_shrink_0()
                .min_h_0()
                .py_3()
                .text_size(px(13.))
                .border_b_1()
                .border_color(content(0.07))
                .child(label)
                .child(values)
        });
        stack(14.)
            .w_full()
            .flex_shrink_0()
            .debug_selector(|| "model-prices".into())
            .child(intro)
            .child(card().child(title("Models")).children(rows))
    }
}

#[test]
fn model_price_labels_keep_significant_digits_and_never_round_a_cost_to_zero() {
    assert_eq!(rate(0.00001), "<$0.0001");
    assert_eq!(rate(0.0125), "$0.0125");
    assert_eq!(rate(0.20), "$0.2");
    assert_eq!(rate(10000.), "$10000");
}
