//! Interactive Pine inputs. Attached marker positions come from the study's
//! inputs; only an unfinished placement and the pointer gesture live here.

use super::draw::{TimeMap, magnet};
use super::paint::{self, XMap};
use super::ui::{PaneGeo, value_format};
use super::{Chart, StudyView};
use crate::dialogs::ConfirmInputs;
use crate::i18n::{tr, trf};
use crate::theme::{self, Theme};
use egui::{CornerRadius, CursorIcon, Id, PointerButton, Pos2, Rect, Response, Sense, Stroke, Ui, Vec2, pos2, vec2};
use opentern_series::study::{InputKind, InputSpec, Inputs, Meta, Placement, Value};
use std::time::Duration;

#[derive(Clone, Copy)]
enum Marker {
    Time(&'static InputSpec),
    Price(&'static InputSpec),
    Point {
        time: &'static InputSpec,
        price: &'static InputSpec,
    },
}

fn interactive_input(spec: &InputSpec) -> bool {
    matches!(spec.kind, InputKind::Time | InputKind::Price { .. })
}

pub(crate) fn has_markers(meta: &Meta) -> bool {
    meta.inputs.iter().any(interactive_input)
}

fn markers(meta: &'static Meta) -> Vec<Marker> {
    let mut rows = std::collections::HashMap::<_, Vec<_>>::new();
    for (index, spec) in meta.inputs.iter().enumerate().filter(|(_, s)| interactive_input(s)) {
        if let Some(inline) = spec.presentation.inline {
            rows.entry((spec.group, inline)).or_default().push((index, spec));
        }
    }
    meta.inputs
        .iter()
        .enumerate()
        .filter(|(_, s)| interactive_input(s))
        .filter_map(|(index, spec)| {
            if let Some(inline) = spec.presentation.inline
                && let [(first, a), (_, b)] = rows[&(spec.group, inline)].as_slice()
                && matches!(a.kind, InputKind::Time) != matches!(b.kind, InputKind::Time)
            {
                let (time, price) = if matches!(a.kind, InputKind::Time) {
                    (*a, *b)
                } else {
                    (*b, *a)
                };
                // The pair goes at its first declaration, whichever coordinate came first.
                return (*first == index).then_some(Marker::Point { time, price });
            }
            Some(match spec.kind {
                InputKind::Time => Marker::Time(spec),
                _ => Marker::Price(spec),
            })
        })
        .collect()
}

impl Marker {
    fn confirmed(self) -> Option<Self> {
        match self {
            Self::Time(s) | Self::Price(s) => s.presentation.confirm.then_some(self),
            Self::Point { time, price } => match (time.presentation.confirm, price.presentation.confirm) {
                (true, true) => Some(self),
                (true, false) => Some(Self::Time(time)),
                (false, true) => Some(Self::Price(price)),
                (false, false) => None,
            },
        }
    }

    fn parts(self) -> (Option<&'static InputSpec>, Option<&'static InputSpec>) {
        match self {
            Self::Time(time) => (Some(time), None),
            Self::Price(price) => (None, Some(price)),
            Self::Point { time, price } => (Some(time), Some(price)),
        }
    }

    fn key(self) -> &'static str {
        match self {
            Self::Time(s) | Self::Price(s) | Self::Point { time: s, .. } => s.id,
        }
    }

    fn label(self) -> String {
        let title = |s: &'static InputSpec| match s.title {
            "" if matches!(s.kind, InputKind::Time) => tr("Time"),
            "" => tr("Price"),
            title => title,
        };
        match self {
            Self::Time(s) | Self::Price(s) => title(s).to_owned(),
            Self::Point { time, price } => format!("{} / {}", title(time), title(price)),
        }
    }

    fn cursor(self) -> CursorIcon {
        match self {
            Self::Time(_) => CursorIcon::ResizeHorizontal,
            Self::Price(_) => CursorIcon::ResizeVertical,
            Self::Point { .. } => CursorIcon::Move,
        }
    }

    fn capture(self, chart: &Chart, geo: &PaneGeo, x: XMap, pos: Pos2, snap_price: bool, out: &mut Inputs) {
        let tm = time_map(chart, x);
        let (time, price) = self.parts();
        if let Some(spec) = time {
            out.set(spec.id, Value::Text(tm.time(pos.x).to_string()));
        }
        if let Some(spec) = price {
            let mut value = geo.y.value(pos.y);
            if snap_price {
                let bar = tm.bar(pos.x).map(|i| &chart.bars[i]);
                value = magnet(bar, value, &geo.y, pos.y);
            }
            out.set(spec.id, Value::Float(value));
        }
    }

    fn position(self, chart: &Chart, study: &StudyView, geo: &PaneGeo, x: XMap) -> Option<MarkerPosition> {
        let (time, price) = self.parts();
        let inputs = &study.inst.inputs;
        let time = time.map(|s| {
            opentern_pine::parse_input_time(inputs.text(s.id), &chart.sym_tz)
                .filter(|&ms| jiff::Timestamp::from_millisecond(ms).is_ok())
        });
        let price = price.map(|s| {
            let v = inputs.float(s.id);
            v.is_finite().then_some(v)
        });
        let (time, price) = match (time, price) {
            (Some(None), _) | (_, Some(None)) => return None,
            (time, price) => (time.flatten(), price.flatten()),
        };
        let center = geo.rect.center();
        Some(MarkerPosition {
            pos: pos2(
                time.map_or(center.x, |time| time_map(chart, x).x(time)),
                price.map_or(center.y, |price| geo.y.y(price)),
            ),
            time,
            price,
        })
    }
}

fn time_map(chart: &Chart, x: XMap) -> TimeMap<'_> {
    TimeMap {
        bars: &chart.bars,
        step: chart.tf.millis().unwrap_or(30 * 86_400_000),
        x,
    }
}

fn study_pane(study: &StudyView) -> u64 {
    match study.meta().placement {
        Placement::Overlay => 0,
        _ => study.pane,
    }
}

fn pane_geo<'a>(chart: &Chart, geos: &'a [PaneGeo], pane: u64) -> Option<&'a PaneGeo> {
    chart
        .panes
        .iter()
        .zip(geos)
        .find_map(|(p, geo)| (p.id == pane).then_some(geo))
}

struct MarkerPosition {
    pos: Pos2,
    time: Option<i64>,
    price: Option<f64>,
}

#[derive(Default)]
pub(crate) struct InputMarkers {
    selected: Option<u64>,
    placement: Option<Placing>,
    drag: Option<Drag>,
}

struct Drag {
    marker: Marker,
    uid: u64,
    meta: &'static Meta,
    offset: Vec2,
    submitted: Pos2,
    submitted_at: Option<f64>,
}

struct Placing {
    target: Target,
    steps: std::vec::IntoIter<Marker>,
    draft: Inputs,
}

enum Target {
    Confirm {
        dialog: Box<ConfirmInputs>,
        symbol: String,
    },
    Reset {
        uid: u64,
        meta: &'static Meta,
        paused: bool,
    },
}

impl InputMarkers {
    pub fn select(&mut self, uid: Option<u64>) {
        if self.selected != uid {
            self.drag = None;
            self.selected = uid;
        }
    }

    pub fn start_confirm(
        &mut self,
        dialog: Box<ConfirmInputs>,
        meta: &'static Meta,
        symbol: &str,
    ) -> Option<Box<ConfirmInputs>> {
        let steps = markers(meta)
            .into_iter()
            .filter_map(Marker::confirmed)
            .collect::<Vec<_>>();
        if steps.is_empty() {
            return Some(dialog);
        }
        self.drag = None;
        self.placement = Some(Placing {
            target: Target::Confirm {
                dialog,
                symbol: symbol.to_owned(),
            },
            steps: steps.into_iter(),
            draft: Inputs::default(),
        });
        None
    }

    pub fn reset(&mut self, study: &StudyView) {
        let (uid, meta) = (study.uid, study.meta());
        self.select(Some(uid));
        if let Some(p) = &mut self.placement
            && let Target::Reset {
                uid: current,
                meta: current_meta,
                paused,
            } = &mut p.target
            && *current == uid
            && std::ptr::eq(*current_meta, meta)
        {
            *paused = false;
            return;
        }
        let steps = markers(meta);
        if !steps.is_empty() {
            self.drag = None;
            self.placement = Some(Placing {
                target: Target::Reset {
                    uid,
                    meta,
                    paused: false,
                },
                steps: steps.into_iter(),
                draft: Inputs::default(),
            });
        }
    }

    pub fn cancel_placement(&mut self) -> bool {
        self.placement.take().is_some()
    }

    pub(super) fn validate(&mut self, chart: &Chart) {
        if self
            .selected
            .is_some_and(|uid| !chart.studies.iter().any(|s| s.uid == uid))
        {
            self.select(None);
        }
        let stale = self.placement.as_ref().is_some_and(|p| match &p.target {
            // The compiled script is for the symbol on which placement began.
            Target::Confirm { symbol, .. } => *symbol != chart.symbol.id,
            Target::Reset { uid, meta, .. } => !chart
                .studies
                .iter()
                .any(|s| s.uid == *uid && std::ptr::eq(s.meta(), *meta)),
        });
        if stale {
            self.cancel_placement();
        }
    }

    pub(super) fn is_placing(&self) -> bool {
        self.placement
            .as_ref()
            .is_some_and(|p| !matches!(p.target, Target::Reset { paused: true, .. }) && !p.steps.as_slice().is_empty())
    }

    pub fn confirmed(&mut self) -> Option<Box<ConfirmInputs>> {
        if !self.placement.as_ref().is_some_and(|p| p.steps.as_slice().is_empty()) {
            return None;
        }
        let Placing {
            target: Target::Confirm { mut dialog, .. },
            draft,
            ..
        } = self.placement.take()?
        else {
            return None;
        };
        dialog.place(draft);
        Some(dialog)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn place(
        &mut self,
        ui: &Ui,
        chart: &mut Chart,
        geos: &[PaneGeo],
        plot: &Response,
        x: XMap,
        theme: &Theme,
        snap_price: bool,
    ) -> bool {
        let Some(p) = &mut self.placement else { return false };
        let Some(&step) = p.steps.as_slice().first() else {
            return false;
        };
        let pane = match p.target {
            Target::Confirm { .. } => 0,
            Target::Reset { uid, .. } => {
                let Some(study) = chart.studies.iter().find(|s| s.uid == uid) else {
                    return false;
                };
                study_pane(study)
            }
        };
        let Some(geo) = pane_geo(chart, geos, pane) else {
            return false;
        };
        let prompt_pane = &geos[0]; // A folded study pane can be too short for the prompt.
        let (prompt, closed) = placement_prompt(ui, chart.id, prompt_pane.rect, theme, &step.label());
        if closed {
            match &mut p.target {
                Target::Reset { paused, .. } => *paused = true,
                Target::Confirm { .. } => {
                    self.cancel_placement();
                }
            }
            return false;
        }
        if ui.rect_contains_pointer(geo.rect) && !ui.rect_contains_pointer(prompt) {
            ui.ctx().set_cursor_icon(CursorIcon::Crosshair);
        }
        if !chart.bars.is_empty()
            && plot.clicked_by(PointerButton::Primary)
            && let Some(pos) = plot.interact_pointer_pos()
            && geo.rect.contains(pos)
            && !prompt.contains(pos)
        {
            step.capture(chart, geo, x, pos, snap_price, &mut p.draft);
            p.steps.next();
            if p.steps.as_slice().is_empty() {
                if let Target::Reset { uid, .. } = p.target {
                    if let Some(s) = chart.studies.iter().find(|s| s.uid == uid) {
                        let mut inputs = s.inst.inputs.clone();
                        inputs.values.extend(std::mem::take(&mut p.draft.values));
                        chart.set_inputs(uid, &inputs);
                    }
                    self.placement = None;
                } else {
                    return true;
                }
            }
        }
        false
    }

    pub(super) fn drag(
        &mut self,
        ui: &Ui,
        chart: &mut Chart,
        geos: &[PaneGeo],
        x: XMap,
        interactive: bool,
        snap_price: bool,
    ) -> bool {
        let Some((study, geo)) = self
            .selected_study(chart, geos)
            .filter(|(s, _)| interactive && s.shown(chart.tf))
        else {
            self.drag = None;
            return false;
        };
        let mut used = false;
        for marker in markers(study.meta()) {
            let id = Id::new(("pine-input-marker", chart.id, study.uid, marker.key()));
            let Some(point) = marker
                .position(chart, study, geo, x)
                .filter(|p| geo.rect.contains(p.pos))
            else {
                continue;
            };
            let hit = Rect::from_center_size(point.pos, Vec2::splat(18.0)).intersect(geo.rect);
            let resp = ui
                .interact(hit, id, Sense::click_and_drag())
                .on_hover_cursor(marker.cursor());
            used |= resp.hovered() || resp.is_pointer_button_down_on();
            if resp.drag_started_by(PointerButton::Primary)
                && let Some(origin) = ui.input(|i| i.pointer.press_origin())
            {
                self.drag = Some(Drag {
                    marker,
                    uid: study.uid,
                    meta: study.meta(),
                    offset: point.pos - origin,
                    submitted: origin,
                    submitted_at: None,
                });
            }
        }
        let Some(drag) = &mut self.drag else { return used };
        if drag.uid != study.uid || !std::ptr::eq(drag.meta, study.meta()) {
            self.drag = None;
            return used;
        }
        let (down, pos, now) = ui.input(|i| (i.pointer.primary_down(), i.pointer.interact_pos(), i.time));
        ui.ctx().set_cursor_icon(drag.marker.cursor());
        if let Some(pos) = pos.filter(|p| *p != drag.submitted) {
            const INTERVAL: f64 = 0.065;
            let delay = drag.submitted_at.map_or(0.0, |time| (time + INTERVAL - now).max(0.0));
            // Let the previous run finish while dragging. The release always
            // submits the final position, even if a run is still in flight.
            if !down || (delay == 0.0 && (drag.submitted_at.is_none() || !chart.computing(drag.uid))) {
                let mut inputs = study.inst.inputs.clone();
                let point = (pos + drag.offset).clamp(geo.rect.min, geo.rect.max);
                drag.marker.capture(chart, geo, x, point, snap_price, &mut inputs);
                if inputs.values != study.inst.inputs.values {
                    chart.set_inputs(drag.uid, &inputs);
                    drag.submitted_at = Some(now);
                }
                drag.submitted = pos;
            } else if delay > 0.0 {
                ui.ctx().request_repaint_after(Duration::from_secs_f64(delay));
            }
        }
        if !down {
            self.drag = None;
        }
        true
    }

    fn selected_study<'a>(&self, chart: &'a Chart, geos: &'a [PaneGeo]) -> Option<(&'a StudyView, &'a PaneGeo)> {
        let uid = self.selected?;
        let study = chart.studies.iter().find(|s| s.uid == uid)?;
        Some((study, pane_geo(chart, geos, study_pane(study))?))
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn paint(
        &self,
        ui: &Ui,
        chart: &Chart,
        geos: &[PaneGeo],
        x: XMap,
        price_axis: Rect,
        time_axis: Rect,
        theme: &Theme,
    ) {
        let Some((study, geo)) = self.selected_study(chart, geos) else {
            return;
        };
        if !geo.rect.is_positive() || !time_axis.is_positive() {
            return;
        }
        let plot = ui.painter_at(geo.rect);
        let axes = ui.painter_at(price_axis.union(time_axis));
        let color = theme.accent;
        let line = Stroke::new(1.0, color.gamma_multiply(0.7));
        let font = theme::regular(11.5);
        for marker in markers(study.meta()) {
            let Some(point) = marker.position(chart, study, geo, x) else {
                continue;
            };
            let (xx, yy) = (point.pos.x, point.pos.y);
            let shown = study.shown(chart.tf);
            if let Some(ms) = point.time
                && geo.rect.x_range().contains(xx)
            {
                if shown && matches!(marker, Marker::Time(_)) {
                    plot.vline(xx, geo.rect.y_range(), line);
                }
                let label = crate::format::crosshair_time(ms, chart.tf, &chart.tz, chart.uses_biquote_session_bars());
                let width = axes.layout_no_wrap(label.clone(), font.clone(), color).size().x + 12.0;
                let width = width.min(time_axis.width());
                let left =
                    (xx - width / 2.0).clamp(time_axis.left(), (time_axis.right() - width).max(time_axis.left()));
                let rect = Rect::from_min_size(pos2(left, time_axis.center().y - 9.0), vec2(width, 18.0));
                paint::scale_tag(&axes, rect, &label, color, font.clone());
            }
            if let Some(price) = point.price
                && geo.rect.y_range().contains(yy)
            {
                if shown && matches!(marker, Marker::Price(_)) {
                    plot.hline(geo.rect.x_range(), yy, line);
                }
                let label = match geo.pct_base {
                    Some(base) if base > 0.0 => crate::format::signed_pct((price / base - 1.0) * 100.0),
                    _ => value_format(chart, geo.format)(price),
                };
                let rect = Rect::from_min_size(
                    pos2(price_axis.left() + 1.0, yy - 8.0),
                    vec2(price_axis.width() - 2.0, 16.0),
                );
                paint::scale_tag(&axes, rect, &label, color, font.clone());
            }
            if shown && geo.rect.contains(point.pos) {
                plot.circle(point.pos, 5.0, theme.popup(), Stroke::new(2.0, color));
            }
        }
    }
}

/// "Select … on the chart" at the bottom of the pane, as Bar Replay's
/// "Click a bar to start from it": the floating bars' surface, a close button.
fn placement_prompt(ui: &Ui, chart: u64, pane: Rect, theme: &Theme, label: &str) -> (Rect, bool) {
    const BTN: f32 = 32.0;
    const PAD: f32 = 5.0;
    let text = trf!("Select {} on the chart", label);
    let font = theme::regular(12.5);
    let mut job = egui::text::LayoutJob::single_section(text, egui::TextFormat::simple(font, theme.text));
    job.wrap = egui::text::TextWrapping::truncate_at_width((pane.width() - 80.0).max(0.0));
    let galley = ui.fonts_mut(|f| f.layout_job(job));
    let h = BTN + PAD * 2.0;
    let rect = Rect::from_center_size(
        pos2(pane.center().x, pane.bottom() - h / 2.0 - 12.0),
        vec2(12.0 + galley.size().x + 8.0 + BTN + PAD, h),
    );
    let radius = CornerRadius::same(12);
    let painter = ui.painter();
    painter.add(ui.visuals().popup_shadow.as_shape(rect, radius));
    painter.rect(
        rect,
        radius,
        theme.popup(),
        Stroke::new(1.0, theme.edge()),
        egui::StrokeKind::Inside,
    );
    painter.galley(
        pos2(rect.left() + 12.0, rect.center().y - galley.size().y / 2.0),
        galley,
        theme.text,
    );
    let close = Rect::from_min_size(pos2(rect.right() - PAD - BTN, rect.top() + PAD), Vec2::splat(BTN));
    let resp = ui.interact(close, Id::new(("input-placement-close", chart)), Sense::click());
    let closed = crate::widgets::tool_button_look(ui, theme, resp, crate::icons::ph::X, tr("Close"), false).clicked();
    (rect, closed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::App;
    use crate::chart::ui::Action;
    use crate::dialogs::Modal;
    use crate::drive::Driver;
    use egui::{Event, Key, Modifiers};
    use opentern_series::study::Format;

    fn script(d: &Driver, source: &str) {
        let dir = d.app.scripts_dir();
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("points.pine"), format!("//@version=6\n{source}")).unwrap();
    }

    fn study(app: &App) -> &StudyView {
        app.chart
            .studies
            .iter()
            .find(|s| s.meta().id == "pine:points.pine")
            .unwrap()
    }

    fn main_maps(d: &Driver) -> (PaneGeo, XMap) {
        let rect = d.app.chart_ui.main_rect;
        let chart = &d.app.chart;
        let scale = &chart.panes[0].scale;
        (
            PaneGeo {
                rect,
                y: super::super::paint::YMap {
                    lo: scale.lo,
                    hi: scale.hi,
                    top: rect.top(),
                    bottom: rect.bottom(),
                    log: chart.log,
                },
                format: Format::Price,
                pct_base: None,
            },
            XMap {
                right: rect.right(),
                right_index: chart.view.right,
                bar_w: chart.view.bar_w,
            },
        )
    }

    fn prompt(d: &mut Driver, input: &str) -> bool {
        d.text_rect(&trf!("Select {} on the chart", input)).is_some()
    }

    fn click_text(d: &mut Driver, text: &str) {
        let rect = d.text_rect(text).unwrap_or_else(|| panic!("missing {text:?}"));
        d.click(rect.center());
    }

    fn handle(d: &Driver, key: &str) -> Option<Rect> {
        d.ctx
            .read_response(Id::new(("pine-input-marker", d.app.chart.id, study(&d.app).uid, key)))
            .map(|r| r.rect)
    }

    fn button(d: &mut Driver, pos: Pos2, pressed: bool) {
        d.frame(vec![Event::PointerButton {
            pos,
            pressed,
            button: PointerButton::Primary,
            modifiers: Modifiers::NONE,
        }]);
    }

    #[test]
    fn pairs_respect_group_ambiguity_order_and_confirmation() {
        let code = r#"//@version=6
indicator("Pairs")
p = input.price(1, "P", inline="same", confirm=false)
s = input.time(1, "S", confirm=true)
t = input.time(1, "T", inline="same", confirm=true)
p2 = input.price(2, "P2", group="Another", inline="same", confirm=true)
n = input.int(1, "N", group="Another", inline="same")
t2 = input.time(2, "T2", group="Another", inline="same", confirm=true)
x = input.time(1, "X", inline="ambiguous", confirm=true)
y = input.price(1, "Y", inline="ambiguous", confirm=true)
z = input.time(1, "Z", inline="ambiguous", confirm=false)
alone = input.price(1, "Alone", group="Other", inline="same")
plot(close)
"#;
        let script = opentern_pine::compile(code, "pairs.pine", opentern_pine::Env::default()).unwrap();
        let all = markers(script.meta());
        let labels = all.iter().copied().map(Marker::label).collect::<Vec<_>>();
        let confirmed = all
            .into_iter()
            .filter_map(Marker::confirmed)
            .map(Marker::label)
            .collect::<Vec<_>>();
        assert_eq!(labels, ["T / P", "S", "T2 / P2", "X", "Y", "Z", "Alone"]);
        assert_eq!(confirmed, ["T", "S", "T2 / P2", "X", "Y"]);
    }

    #[test]
    fn placement_precedes_confirmation_and_attaches_to_its_own_pane() {
        let mut d = Driver::new("points-confirm");
        d.app.layout.magnet = false;
        let default_time = d.app.chart.bars.last().unwrap().time;
        let (geo, _) = main_maps(&d);
        let default_price = (geo.y.lo + geo.y.hi) / 2.0;
        script(
            &d,
            &format!(
                r#"
indicator("Mixed points", overlay=false)
n = input.int(4, "Normal", confirm=true)
p = input.price(1, "Price yes", inline="a", confirm=true)
t = input.time({default_time}, "Time no", inline="a")
p2 = input.price({default_price}, "Price no", inline="b")
t2 = input.time(1, "Time yes", inline="b", confirm=true)
plot(close)
plot(close, force_overlay=true)
plot(n, display=display.none)
plot(p, display=display.none)
plot(t2, display=display.none)
"#
            ),
        );
        d.app.modal = Some(Modal::Indicators(crate::dialogs::Indicators::new(false)));
        d.frame(vec![]);
        click_text(&mut d, tr("My scripts"));
        click_text(&mut d, "Mixed points");
        assert!(prompt(&mut d, "Price yes"));
        assert!(d.app.modal.is_none());
        assert!(!d.app.scripts.iter().any(|r| r.file == "points.pine"));
        assert!(!d.app.chart.studies.iter().any(|s| s.meta().id == "pine:points.pine"));
        let price_pos = d.at(0.68, 0.44);
        let time_pos = d.at(0.74, 0.56);
        let (geo, x) = main_maps(&d);
        let expected_price = geo.y.value(price_pos.y);
        let expected_time = time_map(&d.app.chart, x).time(time_pos.x);
        d.click(price_pos);
        assert!(prompt(&mut d, "Time yes"));
        assert!(d.app.modal.is_none());
        d.click(time_pos);
        assert!(matches!(d.app.modal, Some(Modal::ConfirmInputs(_))));
        assert!(!d.app.scripts.iter().any(|r| r.file == "points.pine"));
        click_text(&mut d, "4");
        d.key(Key::ArrowUp, Modifiers::NONE);
        click_text(&mut d, tr("Ok"));

        let s = study(&d.app);
        assert_ne!(s.pane, 0);
        assert_eq!(s.inst.inputs.float("price_yes"), expected_price);
        assert_eq!(s.inst.inputs.text("time_yes"), expected_time.to_string());
        assert_eq!(
            s.inst.inputs.values["time_no"],
            s.meta().input("time_no").unwrap().default
        );
        assert_eq!(
            opentern_pine::parse_input_time(s.inst.inputs.text("time_no"), &d.app.chart.sym_tz),
            Some(default_time)
        );
        assert_eq!(s.inst.inputs.float("price_no"), default_price);
        assert_eq!(s.inst.out.plots[2].last(), Some(&5.0));
        assert_eq!(s.inst.out.plots[3].last(), Some(&expected_price));
        assert_eq!(s.inst.out.plots[4].last(), Some(&(expected_time as f64)));
        assert_eq!(d.app.scripts.iter().filter(|r| r.file == "points.pine").count(), 1);
        assert!(handle(&d, "time_no").unwrap().center().y > d.app.chart_ui.main_rect.bottom());
        assert!(handle(&d, "time_yes").unwrap().center().y > d.app.chart_ui.main_rect.bottom());
    }

    #[test]
    fn dragging_updates_pine_while_held_and_uses_raw_or_magnet_price() {
        let mut d = Driver::new("points-drag");
        d.app.layout.magnet = false;
        let (geo, x) = main_maps(&d);
        let initial_point = d.at(0.62, 0.66);
        let time = time_map(&d.app.chart, x).time(initial_point.x);
        let price = geo.y.value(initial_point.y);
        let solo_time = time_map(&d.app.chart, x).time(d.at(0.80, 0.5).x);
        let solo_price = geo.y.value(d.at(0.5, 0.33).y);
        script(
            &d,
            &format!(
                r#"
indicator("Draggable points", overlay=true)
p = input.price({price}, "Point price", inline="a")
t = input.time({time}, "Point time", inline="a")
sp = input.price({solo_price}, "Solo price")
st = input.time({solo_time}, "Solo time")
plot(close)
plot(p, display=display.none)
plot(t, display=display.none)
plot(sp, display=display.none)
plot(st, display=display.none)
"#
            ),
        );
        d.app.chart.background = true;
        assert!(!d.app.add_script("points.pine"));
        let uid = study(&d.app).uid;
        d.app.chart_actions(vec![Action::SelectStudy(uid)]);
        d.wait(|a| !a.chart.computing(uid));
        let drawings = d.app.chart.drawings.len();
        let target = d.at(0.68, 0.64);
        let from = handle(&d, "point_time").unwrap().center();
        let (geo, x) = main_maps(&d);
        let expected_price = geo.y.value(target.y);
        let expected_time = time_map(&d.app.chart, x).time(target.x);
        d.move_to(from);
        button(&mut d, from, true);
        d.move_to(target);
        d.wait(|a| study(a).inst.out.plots[1].last() == Some(&expected_price));
        assert!(d.ctx.input(|i| i.pointer.primary_down()));
        assert_eq!(study(&d.app).inst.out.plots[2].last(), Some(&(expected_time as f64)));
        assert_eq!(study(&d.app).inst.inputs.text("point_time"), expected_time.to_string());
        let tick = d.app.chart.symbol.tick_size;
        assert!((expected_price / tick - (expected_price / tick).round()).abs() > 1e-5);
        // Even a position first seen on release reaches the runtime.
        let final_pos = d.at(0.74, 0.69);
        let final_price = geo.y.value(final_pos.y);
        let final_time = time_map(&d.app.chart, x).time(final_pos.x);
        button(&mut d, final_pos, false);
        d.wait(|a| study(a).inst.out.plots[1].last() == Some(&final_price));
        assert_eq!(study(&d.app).inst.out.plots[2].last(), Some(&(final_time as f64)));

        let from = handle(&d, "solo_time").unwrap().center();
        let to = d.at(0.85, 0.49);
        let expected = time_map(&d.app.chart, x).time(to.x);
        d.move_to(from);
        button(&mut d, from, true);
        d.move_to(to);
        d.wait(|a| study(a).inst.out.plots[4].last() == Some(&(expected as f64)));
        button(&mut d, to, false);

        d.app.layout.magnet = true;
        let from = handle(&d, "solo_price").unwrap().center();
        let i = time_map(&d.app.chart, x).bar(d.at(0.68, 0.5).x).unwrap();
        let expected = d.app.chart.bars[i].high;
        let to = pos2(x.x(i as f64), geo.y.y(expected) - 2.0);
        d.move_to(from);
        button(&mut d, from, true);
        d.move_to(to);
        d.wait(|a| study(a).inst.out.plots[3].last() == Some(&expected));
        button(&mut d, to, false);
        assert_eq!(d.app.chart.drawings.len(), drawings);
        assert_eq!(d.app.chart.panes[0].scale.lo, geo.y.lo);
        assert_eq!(d.app.chart.panes[0].scale.hi, geo.y.hi);
    }

    #[test]
    fn reset_keeps_a_private_draft_until_complete_and_saves_only_inputs() {
        let mut d = Driver::new("points-reset");
        d.app.layout.magnet = false;
        let source = r#"
indicator("Resettable points", overlay=true)
p = input.price(1, "Solo price")
t = input.time(1, "Solo time")
p2 = input.price(2, "Pair price", inline="a")
t2 = input.time(2, "Pair time", inline="a")
n = input.int(17, "Length")
plot(close)
plot(p, display=display.none)
plot(t2, display=display.none)
"#;
        script(&d, source);
        assert!(!d.app.add_script("points.pine"));
        let uid = study(&d.app).uid;
        let committed = study(&d.app).inst.inputs.clone();
        let start = |d: &mut Driver| {
            d.app.chart_actions(vec![Action::StudyMenu(uid, d.at(0.20, 0.20))]);
            d.frame(vec![]);
            click_text(d, tr("Reset points"));
        };

        start(&mut d);
        assert!(prompt(&mut d, "Solo price"));
        d.click(d.at(0.67, 0.46));
        assert!(prompt(&mut d, "Solo time"));
        assert_eq!(study(&d.app).inst.inputs, committed);
        assert_eq!(study(&d.app).inst.out.plots[1].last(), Some(&1.0));
        d.key(Key::Escape, Modifiers::NONE);
        assert!(!prompt(&mut d, "Solo time"));
        assert_eq!(study(&d.app).inst.inputs, committed);

        start(&mut d);
        assert!(prompt(&mut d, "Solo price"));
        let first = d.at(0.62, 0.41);
        let second = d.at(0.70, 0.43);
        let third = d.at(0.77, 0.72);
        let (geo, x) = main_maps(&d);
        d.click(first);
        let close = d
            .ctx
            .read_response(Id::new(("input-placement-close", d.app.chart.id)))
            .unwrap()
            .rect;
        d.click(close.center());
        assert!(!prompt(&mut d, "Solo time"));
        assert_eq!(study(&d.app).inst.inputs, committed);
        start(&mut d);
        assert!(prompt(&mut d, "Solo time"));
        d.click(second);
        assert!(prompt(&mut d, "Pair time / Pair price"));
        assert_eq!(study(&d.app).inst.inputs, committed);
        d.click(third);
        assert!(d.app.modal.is_none());
        let inputs = &study(&d.app).inst.inputs;
        assert_eq!(inputs.float("solo_price"), geo.y.value(first.y));
        assert_eq!(
            inputs.text("solo_time"),
            time_map(&d.app.chart, x).time(second.x).to_string()
        );
        assert_eq!(inputs.float("pair_price"), geo.y.value(third.y));
        assert_eq!(
            inputs.text("pair_time"),
            time_map(&d.app.chart, x).time(third.x).to_string()
        );
        assert_eq!(inputs.int("length"), 17);
        assert_eq!(
            study(&d.app).inst.out.plots[1].last(),
            Some(&inputs.float("solo_price"))
        );

        let persisted = d.app.chart.saved_studies().into_iter().find(|s| s.uid == uid).unwrap();
        assert_eq!(persisted.inputs, *inputs);
        let mut restored = Driver::new("points-restore");
        script(&restored, source);
        restored.app.chart.pending_scripts.push(persisted);
        restored.app.sync_scripts();
        assert!(restored.app.modal.is_none());
        assert_eq!(study(&restored.app).inst.inputs, *inputs);
        let uid = study(&restored.app).uid;
        restored.app.chart_actions(vec![Action::SelectStudy(uid)]);
        restored.frame(vec![]);
        let before = handle(&restored, "pair_time").unwrap().center();
        restored.app.chart_actions(vec![Action::StudySettings(uid)]);
        restored.frame(vec![]);
        let old_price = inputs.float("pair_price");
        let places = crate::widgets::decimals_of(old_price)
            .max(restored.app.chart.precision())
            .max(1);
        click_text(&mut restored, &format!("{old_price:.places$}"));
        let new_price = (geo.y.lo + geo.y.hi) / 2.0;
        restored.key(Key::A, Modifiers::COMMAND);
        restored.frame(vec![Event::Text(new_price.to_string())]);
        click_text(&mut restored, tr("Ok"));
        assert_eq!(study(&restored.app).inst.inputs.float("pair_price"), new_price);
        assert_ne!(handle(&restored, "pair_time").unwrap().center().y, before.y);
    }
}
