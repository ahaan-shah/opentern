//! A table's filter: which rows a column's rules let through, and the card
//! under its heading they're picked in. It only hides rows.

use super::csv::Index;
use super::values::{Key, Style, date, number};
use crate::app::App;
use crate::i18n::tr;
use crate::icons::ph;
use crate::motion;
use crate::theme::{self, Theme};
use crate::widgets as w;
use egui::{Align2, CornerRadius, CursorIcon, Id, Key as K, Modifiers, Rect, Sense, Ui, pos2, vec2};
use rayon::prelude::*;
use std::collections::{BTreeMap, HashMap, HashSet};

/// The values ticked: all, all but these, or only these.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Pick {
    Except(HashSet<String>),
    Only(HashSet<String>),
}

impl Pick {
    fn has(&self, v: &str) -> bool {
        match self {
            Pick::Except(s) => !s.contains(v),
            Pick::Only(s) => s.contains(v),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Test {
    #[default]
    Contains,
    More,
    Less,
}

/// What a column asks of its rows.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Rule {
    pub pick: Pick,
    pub test: Test,
    pub with: String,
}

impl Default for Rule {
    fn default() -> Rule {
        Rule {
            pick: Pick::Except(HashSet::new()),
            test: Test::Contains,
            with: String::new(),
        }
    }
}

impl Rule {
    /// It lets everything through.
    pub fn idle(&self) -> bool {
        self.with.trim().is_empty() && matches!(&self.pick, Pick::Except(s) if s.is_empty())
    }

    /// Ready to ask of many cells: what they're compared with is read once.
    fn ready(&self, style: Style) -> impl Fn(&str) -> bool + Sync + '_ {
        let with = self.with.trim();
        let small = with.to_lowercase();
        let (n, d) = (number(with, style.comma), date(with, style.day_first));
        move |cell: &str| {
            let beyond = |a: f64, b: f64| if self.test == Test::More { a > b } else { a < b };
            let passes = match self.test {
                _ if small.is_empty() => true,
                Test::Contains => cell.to_lowercase().contains(&small),
                _ => match (n, d) {
                    (Some(n), _) => number(cell, style.comma).is_some_and(|x| beyond(x, n)),
                    (_, Some(d)) => date(cell, style.day_first).is_some_and(|x| beyond(x, d)),
                    // By the alphabet, as they'd be sorted.
                    _ => {
                        let order = cell.to_lowercase().cmp(&small);
                        !cell.trim().is_empty() && order.is_gt() == (self.test == Test::More) && order.is_ne()
                    }
                },
            };
            passes && self.pick.has(cell)
        }
    }
}

/// How a whole column writes its numbers and dates.
pub(crate) fn style_of(text: &str, index: &Index, from: usize, column: usize) -> Style {
    let rows = from..index.len();
    let votes = rows
        .into_par_iter()
        .fold(
            || [0usize; 4],
            |mut v, r| {
                Style::vote(&index.cell(text, r, column), &mut v);
                v
            },
        )
        .reduce(|| [0; 4], |a, b| std::array::from_fn(|i| a[i] + b[i]));
    Style::by(votes)
}

/// The rows (with the header's, `from` 1) that every rule lets through.
pub(crate) fn rows(text: &str, index: &Index, from: usize, rules: &BTreeMap<usize, Rule>) -> Vec<u32> {
    let ready: Vec<_> = rules
        .iter()
        .filter(|(_, r)| !r.idle())
        .map(|(c, r)| (*c, r.ready(style_of(text, index, from, *c))))
        .collect();
    let head = 0..from.min(index.len());
    let passes = |r: &usize| ready.iter().all(|(c, ok)| ok(&index.cell(text, *r, *c)));
    let rest: Vec<usize> = (from..index.len()).into_par_iter().filter(passes).collect();
    head.chain(rest).map(|r| r as u32).collect()
}

/// A column's values and how many rows have each, of the rows the other
/// columns let through; in the order they'd be sorted.
pub(crate) fn values(
    text: &str,
    index: &Index,
    from: usize,
    rules: &BTreeMap<usize, Rule>,
    column: usize,
) -> Vec<(String, usize)> {
    let mut others = rules.clone();
    others.remove(&column);
    let shown = rows(text, index, from, &others);
    let counts = shown[from.min(shown.len())..]
        .par_iter()
        .fold(HashMap::<String, usize>::new, |mut m, r| {
            let cell = index.cell(text, *r as usize, column);
            match m.get_mut(cell.as_ref()) {
                Some(n) => *n += 1,
                None => {
                    m.insert(cell.into_owned(), 1);
                }
            }
            m
        })
        .reduce(HashMap::new, |mut a, b| {
            for (k, n) in b {
                *a.entry(k).or_default() += n;
            }
            a
        });
    let style = Style::of(counts.keys().map(String::as_str));
    let mut all: Vec<(Key, (String, usize))> = counts.into_iter().map(|v| (Key::of(&v.0, style), v)).collect();
    all.par_sort_by(|a, b| a.0.order(&b.0, false).then_with(|| a.1.0.cmp(&b.1.0)));
    all.into_iter().map(|v| v.1).collect()
}

/// The card, while it's open.
#[derive(Default)]
pub(crate) struct Card {
    pub column: usize,
    /// Under this.
    pub at: Option<Rect>,
    pub search: String,
    /// The column's values; none yet while they're counted.
    pub values: Option<Vec<(String, usize)>>,
    /// Those the search finds: for what it says.
    found: Option<(String, Vec<usize>)>,
    fresh: bool,
}

impl Card {
    pub fn new(column: usize, at: Rect) -> Card {
        Card {
            column,
            at: Some(at),
            fresh: true,
            ..Default::default()
        }
    }
}

const WIDE: f32 = 264.0;
const VALUE_H: f32 = 28.0;

impl App {
    /// The filter's card, under the heading it's for.
    pub(super) fn filter_card(&mut self, ui: &Ui, t: &Theme, id: Id) {
        let a = self.editor.active;
        let Some(d) = self.editor.docs.get_mut(a) else { return };
        let title = d.table_heading(d.table.card.as_ref().map_or(0, |c| c.column));
        let Some(card) = &mut d.table.card else { return };
        let Some(at) = card.at else { return };
        let mut rule = d.table.rules.get(&card.column).cloned().unwrap_or_default();
        let was = rule.clone();
        let mut open = true;
        let mut done = false;
        let ctx = ui.ctx().clone();
        egui::Popup::new(id.with("filter-card"), ctx.clone(), at, ui.layer_id())
            .open_bool(&mut open)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .gap(4.0)
            .show(|ui| {
                ui.set_width(WIDE);
                ui.spacing_mut().item_spacing.y = 6.0;
                ui.horizontal(|ui| {
                    let idle = rule.idle();
                    let room = WIDE - if idle { 4.0 } else { 60.0 };
                    let p = ui.painter().clone();
                    let name = crate::format::elide_to(&p, &title, &theme::semibold(13.0), room);
                    ui.add_space(4.0);
                    ui.label(egui::RichText::new(name).font(theme::semibold(13.0)).color(t.text));
                    if !idle {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if w::text_link(ui, t, tr("Clear")).clicked() {
                                rule = Rule::default();
                            }
                        });
                    }
                });
                // A condition, then the values to tick.
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    let name = |x: Test| match x {
                        Test::Contains => tr("Contains"),
                        Test::More => tr("More than"),
                        Test::Less => tr("Less than"),
                    };
                    let all = [Test::Contains, Test::More, Test::Less];
                    let font = egui::TextStyle::Button.resolve(ui.style());
                    let wide = (w::widest(ui, font, all.map(name)) + 46.0).min(WIDE * 0.55);
                    w::combo("filter-test")
                        .width(wide)
                        .selected_text(name(rule.test))
                        .truncate()
                        .show_ui(ui, |ui| {
                            for x in all {
                                w::option_value(ui, &mut rule.test, x, name(x));
                            }
                        });
                    ui.add(w::field(&mut rule.with).desired_width(f32::INFINITY));
                });
                let resp = w::search_field(ui, t, &mut card.search, tr("Search"), WIDE);
                // (After a tick too: letters there aren't the app's shortcuts.)
                let idle = ctx.memory(|m| m.focused().is_none());
                if std::mem::take(&mut card.fresh) || idle {
                    resp.request_focus();
                }
                let Some(values) = &card.values else {
                    let (r, _) = ui.allocate_exact_size(vec2(WIDE, 4.0 * VALUE_H), Sense::hover());
                    w::paint_spinner(ui, Rect::from_center_size(r.center(), vec2(18.0, 18.0)), t.text3);
                    return;
                };
                let wanted = card.search.trim().to_lowercase();
                if card.found.as_ref().is_none_or(|f| f.0 != wanted) {
                    let has = |i: &usize| wanted.is_empty() || values[*i].0.to_lowercase().contains(&wanted);
                    let found = (0..values.len()).into_par_iter().filter(has).collect();
                    card.found = Some((wanted.clone(), found));
                }
                let found = card.found.as_ref().map_or(&[][..], |f| f.1.as_slice());
                // Enter shows what was found, and only that.
                if !wanted.is_empty()
                    && !found.is_empty()
                    && ui.input(|i| i.key_pressed(K::Enter))
                    && (resp.has_focus() || resp.lost_focus())
                {
                    rule.pick = Pick::Only(found.iter().map(|i| values[*i].0.clone()).collect());
                    done = true;
                }
                if ui.input_mut(|i| i.consume_key(Modifiers::NONE, K::Escape)) {
                    done = true;
                }
                ui.spacing_mut().item_spacing.y = 0.0;
                if !found.is_empty() {
                    let all = found.iter().all(|i| rule.pick.has(&values[*i].0));
                    if value(ui, t, tr("All"), None, all, false).clicked() {
                        tick(
                            &mut rule.pick,
                            found.iter().map(|i| values[*i].0.as_str()),
                            !all,
                            wanted.is_empty(),
                        );
                    }
                }
                let tall = VALUE_H * found.len().min(7) as f32;
                egui::ScrollArea::vertical()
                    .id_salt("filter-values")
                    .max_height(tall)
                    .min_scrolled_height(tall)
                    .show_rows(ui, VALUE_H, found.len(), |ui, range| {
                        for i in &found[range] {
                            let (v, n) = &values[*i];
                            let on = rule.pick.has(v);
                            let blank = v.trim().is_empty();
                            let name = if blank { tr("Blank") } else { v.as_str() };
                            if value(ui, t, name, Some(*n), on, blank).clicked() {
                                tick(&mut rule.pick, [v.as_str()].into_iter(), !on, false);
                            }
                        }
                    });
                if found.is_empty() {
                    let (r, _) = ui.allocate_exact_size(vec2(WIDE, 2.0 * VALUE_H), Sense::hover());
                    ui.painter().text(
                        r.center(),
                        Align2::CENTER_CENTER,
                        tr("No matches"),
                        theme::regular(12.5),
                        t.text3,
                    );
                }
            });
        let column = card.column;
        if !open || done {
            d.table.card = None;
            ctx.memory_mut(|m| m.request_focus(id));
        }
        if rule != was {
            d.set_rule(&ctx, column, rule);
        }
    }
}

/// Ticks or unticks values (`every`: all there are).
fn tick<'a>(pick: &mut Pick, values: impl Iterator<Item = &'a str>, on: bool, every: bool) {
    if every {
        *pick = if on {
            Pick::Except(HashSet::new())
        } else {
            Pick::Only(HashSet::new())
        };
        return;
    }
    for v in values {
        match pick {
            Pick::Except(s) if on => s.remove(v),
            Pick::Only(s) if !on => s.remove(v),
            Pick::Except(s) | Pick::Only(s) => s.insert(v.to_string()),
        };
    }
}

/// A value's row: its tick, its name, how many rows have it.
fn value(ui: &mut Ui, t: &Theme, name: &str, count: Option<usize>, on: bool, quiet: bool) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), VALUE_H), Sense::click());
    let hover = motion::hover(&resp);
    let p = ui.painter();
    p.rect_filled(r, CornerRadius::same(7), motion::with_alpha(t.hover_wash(), hover));
    if on {
        let at = pos2(r.left() + 14.0, r.center().y);
        p.text(at, Align2::CENTER_CENTER, ph::CHECK, theme::regular(13.0), t.accent);
    }
    let mut right = r.right() - 8.0;
    if let Some(n) = count {
        let n = crate::format::grouped(n as f64, 0);
        right = p
            .text(
                pos2(right, r.center().y),
                Align2::RIGHT_CENTER,
                n,
                theme::regular(12.0),
                t.text3,
            )
            .left()
            - 8.0;
    }
    let ink = if quiet || !on { t.text3 } else { t.text };
    let one: String = name
        .chars()
        .take(200)
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let mut job = egui::text::LayoutJob::simple_singleline(one, theme::regular(13.0), ink);
    job.wrap = egui::text::TextWrapping::truncate_at_width((right - r.left() - 28.0).max(8.0));
    let g = p.layout_job(job);
    p.galley(pos2(r.left() + 28.0, r.center().y - g.size().y / 2.0), g, ink);
    resp.on_hover_cursor(CursorIcon::PointingHand)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rules_let_rows_through() {
        let text = "name,n,day\nAnn,10,2026-01-02\nbob,9,2026-03-01\n,\"1,200\",\nAnna,x,2025-12-31\n";
        let index = Index::read(text);
        let shown = |rules: &[(usize, Rule)]| rows(text, &index, 1, &rules.iter().cloned().collect());
        let test = |test, with: &str| Rule {
            test,
            with: with.into(),
            ..Default::default()
        };
        assert_eq!(shown(&[]), [0, 1, 2, 3, 4]);
        assert_eq!(shown(&[(0, test(Test::Contains, "ANN"))]), [0, 1, 4]);
        assert_eq!(shown(&[(1, test(Test::More, "9"))]), [0, 1, 3]);
        assert_eq!(shown(&[(1, test(Test::Less, "10"))]), [0, 2]);
        assert_eq!(shown(&[(2, test(Test::More, "1 Jan 2026"))]), [0, 1, 2]);
        assert_eq!(shown(&[(0, test(Test::More, "ann"))]), [0, 2, 4]);
        let mut pick = Pick::Except(HashSet::new());
        tick(&mut pick, ["", "bob"].into_iter(), false, false);
        let rule = Rule {
            pick: pick.clone(),
            ..Default::default()
        };
        assert_eq!(shown(&[(0, rule.clone()), (1, test(Test::Less, "11"))]), [0, 1]);
        // What there is to tick leaves this column's own rule out.
        let rules = [(0, rule), (1, test(Test::Less, "1000"))].into_iter().collect();
        let names: Vec<_> = values(text, &index, 1, &rules, 0).into_iter().map(|v| v.0).collect();
        assert_eq!(names, ["Ann", "bob"]);
        tick(&mut pick, ["", "bob"].into_iter(), true, false);
        assert_eq!(pick, Pick::Except(HashSet::new()));
        tick(&mut pick, [].into_iter(), false, true);
        tick(&mut pick, ["Ann"].into_iter(), true, false);
        assert_eq!(pick, Pick::Only(HashSet::from(["Ann".to_string()])));
    }
}
