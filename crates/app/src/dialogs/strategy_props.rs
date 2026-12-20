//! The Strategy Tester's Properties: capital, order size, pyramiding,
//! commission, slippage, margin and fills, overriding what the script's
//! `strategy(...)` says. Overrides are saved per script file (settings key
//! `strategy_props:<file>`), so they follow the script onto any chart, and
//! "Reset" goes back to the script's own values. The equity chart's colours
//! are here too; they're the same for every strategy (settings key
//! `report_colors`). Execution mark style is saved per script.

use super::{Done, form_row, frame, section};
use crate::app::App;
use crate::chart::TradeMarkStyle;
use crate::i18n::{tr, trf};
use crate::theme::Theme;
use egui::Ui;
use opentern_engine::{Commission, MarginCalls, Props, QtyType};

pub struct StrategyProps {
    file: String,
    name: String,
    /// What the script declares.
    base: Props,
    p: Props,
    marks: TradeMarkStyle,
    /// The equity chart's colours: equity, buy & hold, drawdown (none for
    /// the theme's).
    colors: [Option<opentern_series::Rgba>; 3],
}

const KEY: &str = "strategy_props:";
const MARK_STYLE_KEY: &str = "strategy_mark_style:";

impl App {
    /// Saved overrides of a script's `strategy(...)` properties.
    pub(crate) fn strategy_overrides(&self, file: &str) -> serde_json::Value {
        self.store
            .value(&format!("{KEY}{file}"))
            .and_then(|j| serde_json::from_str(&j).ok())
            .unwrap_or_else(|| serde_json::json!({}))
    }

    /// Saves overrides and reruns every copy of the script.
    pub(crate) fn set_strategy_overrides(&mut self, file: &str, over: serde_json::Value) {
        let empty = over.as_object().is_none_or(|o| o.is_empty());
        let key = format!("{KEY}{file}");
        let _ = if empty {
            self.store.set_value(&key, "")
        } else {
            self.store.set_value(&key, &over.to_string())
        };
        let file = file.to_string();
        self.each_chart(|a| {
            for i in 0..a.scripts.len() {
                if a.scripts[i].file == file && a.scripts[i].lang.in_process() {
                    a.compile_pine(i);
                }
            }
            a.strategies.key = (0, 0, 0, false);
        });
    }

    pub(crate) fn strategy_mark_style(&self, file: &str) -> TradeMarkStyle {
        self.store
            .value(&format!("{MARK_STYLE_KEY}{file}"))
            .and_then(|json| serde_json::from_str(&json).ok())
            .unwrap_or_default()
    }

    pub(crate) fn set_strategy_mark_style(&mut self, file: &str, style: TradeMarkStyle) {
        let key = format!("{MARK_STYLE_KEY}{file}");
        let json = if style == TradeMarkStyle::default() {
            String::new()
        } else {
            serde_json::to_string(&style).expect("booleans")
        };
        if self.store.set_value(&key, &json).is_ok() {
            self.each_chart(|a| a.strategies.key = (0, 0, 0, false));
        }
    }

    /// Opens Properties for the strategy on the chart with study `uid`.
    pub(crate) fn open_strategy_props(&mut self, uid: u64) {
        let Some(run) = self.scripts.iter().find(|r| r.uid == Some(uid)) else {
            return;
        };
        let mintick = self.chart.symbol.tick_size;
        let min_qty = crate::pine_host::min_qty_of(&self.chart.symbol);
        let base = Props::from_json(&run.props, mintick, min_qty);
        let over = self.strategy_overrides(&run.file);
        let p = Props::from_json(&opentern_engine::merge_json(&run.props, &over), mintick, min_qty);
        let name = self
            .chart
            .studies
            .iter()
            .find(|s| s.uid == uid)
            .map(|s| s.meta().short.to_string())
            .unwrap_or_else(|| run.file.clone());
        let colors = self.strategies.colors.unwrap_or_else(|| {
            crate::equity::parse_colors(&self.store.value(crate::equity::COLORS_KEY).unwrap_or_default())
        });
        self.modal = Some(super::Modal::StrategyProps(Box::new(StrategyProps {
            file: run.file.clone(),
            name,
            base,
            p,
            colors,
            marks: self.strategy_mark_style(&run.file),
        })));
    }
}

/// A number box with its unit after it (none when `unit` is empty).
fn number(ui: &mut Ui, key: &str, v: &mut f64, step: f64, min: f64, max: f64, unit: &str) {
    crate::widgets::amount(ui, egui::Id::new(("props", key)), v, step, min, max, 6, unit);
}

impl StrategyProps {
    pub fn show(&mut self, ui: &mut Ui, app: &mut App, t: &Theme) -> Done {
        let mut done = Done::Keep;
        let title = trf!("{} — properties", self.name);
        // Room for the buttons; the form scrolls on short windows.
        let max_h = (ui.ctx().content_rect().height() - 190.0).max(200.0);
        if frame(ui, t, &title, 440.0, |ui| {
            // Full width, so the scrollbar sits at the dialog's right edge.
            egui::ScrollArea::vertical()
                .auto_shrink([false, true])
                .max_height(max_h)
                .show(ui, |ui| {
                    self.form(ui, t);
                    // `OPENTERN_STILL=…,scroll-end` (screenshots): the Style switches.
                    if std::env::var("OPENTERN_STILL").is_ok_and(|v| v.split(',').any(|p| p == "scroll-end")) {
                        ui.scroll_to_cursor(Some(egui::Align::BOTTOM));
                    }
                });
            let p = &mut self.p;
            let changed = p.diff_json(&self.base).as_object().is_some_and(|o| !o.is_empty())
                || self.colors != [None; 3]
                || self.marks != TradeMarkStyle::default();
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if crate::widgets::button(ui, crate::widgets::Kind::Secondary, changed, None, tr("Reset")).clicked() {
                    self.p = self.base.clone();
                    self.colors = [None; 3];
                    self.marks = TradeMarkStyle::default();
                }
                ui.add_space((ui.available_width() - 168.0).max(0.0));
                if crate::widgets::secondary(ui, tr("Cancel")).clicked() {
                    done = Done::Close;
                }
                if crate::widgets::primary(ui, tr("Ok")).clicked() {
                    let over = self.p.diff_json(&self.base);
                    if over != app.strategy_overrides(&self.file) {
                        app.set_strategy_overrides(&self.file, over);
                    }
                    if self.marks != app.strategy_mark_style(&self.file) {
                        app.set_strategy_mark_style(&self.file, self.marks);
                    }
                    let json = if self.colors == [None; 3] {
                        String::new()
                    } else {
                        crate::equity::colors_json(&self.colors)
                    };
                    let _ = app.store.set_value(crate::equity::COLORS_KEY, &json);
                    app.each_chart(|a| a.strategies.colors = Some(self.colors));
                    done = Done::Close;
                }
            });
        }) {
            done = Done::Close;
        }
        done
    }

    fn form(&mut self, ui: &mut Ui, t: &Theme) {
        let p = &mut self.p;
        section(ui, t, tr("Capital and size"));
        form_row(ui, t, tr("Initial capital"), |ui| {
            number(ui, "capital", &mut p.initial_capital, 100.0, 0.01, 1e15, "");
        });
        form_row(ui, t, tr("Order size"), |ui| {
            let step = 1.0;
            number(ui, "qty", &mut p.qty_value, step, 0.0, 1e12, "");
            crate::widgets::combo("props-qty")
                .selected_text(match p.qty_type {
                    QtyType::Fixed => tr("Contracts"),
                    QtyType::Cash => tr("Cash"),
                    QtyType::PercentOfEquity => tr("% of equity"),
                })
                .width(110.0)
                .show_ui(ui, |ui| {
                    crate::widgets::option_value(ui, &mut p.qty_type, QtyType::Fixed, tr("Contracts"));
                    crate::widgets::option_value(ui, &mut p.qty_type, QtyType::Cash, tr("Cash"));
                    crate::widgets::option_value(ui, &mut p.qty_type, QtyType::PercentOfEquity, tr("% of equity"));
                });
        });
        form_row(ui, t, tr("Pyramiding"), |ui| {
            let mut v = p.pyramiding.max(1) as f64;
            number(ui, "pyramiding", &mut v, 1.0, 1.0, 100.0, tr("orders"));
            p.pyramiding = v as u32;
        });
        section(ui, t, tr("Costs"));
        form_row(ui, t, tr("Commission"), |ui| {
            number(ui, "commission", &mut p.commission_value, 0.01, 0.0, 1e9, "");
            crate::widgets::combo("props-comm")
                .selected_text(match p.commission {
                    Commission::Percent => "%",
                    Commission::CashPerContract => tr("Per contract"),
                    Commission::CashPerOrder => tr("Per order"),
                })
                .width(110.0)
                .show_ui(ui, |ui| {
                    crate::widgets::option_value(ui, &mut p.commission, Commission::Percent, "%");
                    crate::widgets::option_value(
                        ui,
                        &mut p.commission,
                        Commission::CashPerContract,
                        tr("Per contract"),
                    );
                    crate::widgets::option_value(ui, &mut p.commission, Commission::CashPerOrder, tr("Per order"));
                });
        });
        form_row(ui, t, tr("Slippage"), |ui| {
            let mut v = p.slippage as f64;
            number(ui, "slippage", &mut v, 1.0, 0.0, 10_000.0, tr("ticks"));
            p.slippage = v as u32;
        });
        section(ui, t, tr("Margin"));
        form_row(ui, t, tr("Margin for long positions"), |ui| {
            number(ui, "margin-long", &mut p.margin_long, 1.0, 0.0, 100.0, "%");
        });
        form_row(ui, t, tr("Margin for short positions"), |ui| {
            number(ui, "margin-short", &mut p.margin_short, 1.0, 0.0, 100.0, "%");
        });
        let maintenance_tip = tr(
            "A margin call comes when equity falls below half the margin in use. It sells just enough to cover the full margin again, at the price where equity crossed that line. A reversal a little short of margin opens smaller.",
        );
        let strict_tip = tr(
            "A margin call comes as soon as equity falls below the full margin. It sells four times the shortfall, at the bar's price then. A reversal opens at full size even when a little short of margin, and is trimmed by a margin call.",
        );
        form_row(ui, t, crate::i18n::trc("rule", "Margin calls"), |ui| {
            let (name, tip) = match p.margin_calls {
                MarginCalls::Maintenance => (tr("Maintenance"), maintenance_tip),
                MarginCalls::Strict => (tr("Strict"), strict_tip),
            };
            crate::widgets::combo("props-margin-calls")
                .selected_text(name)
                .width(110.0)
                .show_ui(ui, |ui| {
                    crate::widgets::option_value(ui, &mut p.margin_calls, MarginCalls::Maintenance, tr("Maintenance"))
                        .on_hover_text(maintenance_tip);
                    crate::widgets::option_value(ui, &mut p.margin_calls, MarginCalls::Strict, tr("Strict"))
                        .on_hover_text(strict_tip);
                })
                .response
                .on_hover_text(tip);
        });
        section(ui, t, tr("Fills"));
        form_row(ui, t, tr("Fill orders on bar close"), |ui| {
            crate::widgets::checkbox(ui, &mut p.process_orders_on_close, "");
        });
        let info = |ui: &mut Ui, tip: &str| {
            ui.label(
                egui::RichText::new(crate::icons::ph::INFO)
                    .font(crate::theme::regular(14.0))
                    .color(t.text3),
            )
            .on_hover_text(tip);
        };
        form_row(ui, t, tr("Bar magnifier"), |ui| {
            crate::widgets::checkbox(ui, &mut p.magnifier, "");
            info(
                ui,
                tr("Fills orders on past bars along the smaller bars inside them, as TradingView's bar magnifier does"),
            );
        });
        form_row(ui, t, tr("Fill on real prices"), |ui| {
            crate::widgets::checkbox(ui, &mut p.standard_ohlc, "");
            info(
                ui,
                tr("On a Heikin Ashi chart, fills orders at the real prices, not the chart's"),
            );
        });
        section(ui, t, tr("Colours"));
        let shown = crate::equity::colors(t, &self.colors);
        for (i, name) in [tr("Equity"), tr("Buy & hold"), tr("Drawdown")].into_iter().enumerate() {
            form_row(ui, t, name, |ui| {
                let mut c = crate::chart::style::rgba(shown[i]);
                if super::color::color_button(ui, t, &mut c) {
                    self.colors[i] = Some(c);
                }
            });
        }
        // The trade marks on the chart (TradingView's Style tab).
        section(ui, t, tr("Style"));
        for (name, on) in [
            (tr("Trades on chart"), &mut self.marks.trades),
            (tr("Signal labels"), &mut self.marks.signal_labels),
            (tr("Quantity"), &mut self.marks.quantity),
            (tr("Trade links"), &mut self.marks.links),
            (tr("Position average price"), &mut self.marks.average),
        ] {
            form_row(ui, t, name, |ui| {
                crate::widgets::checkbox(ui, on, "");
            });
        }
    }
}
