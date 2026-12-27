//! The charts over a market or an index for the agent (`analysis.rs`):
//! what each one shows, as numbers, and the `market_overview` tool that
//! opens them, zooms into a sector and picks the lines.

use super::control::{Wait, Waiting, list, norm, st};
use super::cursor::Spot;
use super::markets::round;
use super::tools::{error, pretty, text};
use crate::analysis::{self, Chart, ChartState, Item, Set};
use crate::app::App;
use crate::indices::Metric;
use opentern_data::overview::{Board, Market, Period};
use serde_json::{Value, json};
use std::time::Instant;

/// The most members a chart's answer lists (biggest first), and how many
/// points of a line it gives.
const MOST: usize = 60;
const POINTS: usize = 13;
/// A correlation table this wide at most.
const CORR: usize = 16;

/// A chart by its name, as the picker has it or shorter.
pub(super) fn chart_named(s: &str) -> Option<Chart> {
    Some(match norm(s).as_str() {
        "map" | "heatmap" | "treemap" => Chart::Map,
        "all" | "charts" | "everything" => Chart::All,
        "performance" | "lines" => Chart::Performance,
        "leaders" | "laggards" | "leadersandlaggards" | "ranking" => Chart::Ranking,
        "returns" | "returnsbyperiod" => Chart::Returns,
        "rotation" | "rrg" => Chart::Rotation,
        "correlation" | "correlations" => Chart::Correlation,
        "contribution" | "contributions" => Chart::Contribution,
        "valuation" => Chart::Valuation,
        _ => return None,
    })
}

/// The items a list of names means, as they're keyed: whole names first,
/// then their start. `Err`: the one that matches nothing.
fn keys_named(set: &Set, names: &[String]) -> Result<Vec<String>, String> {
    let all: Vec<&Item> = set.bench.iter().chain(&set.items).collect();
    names
        .iter()
        .map(|want| {
            let n = norm(want);
            let bench = set
                .bench
                .as_ref()
                .filter(|_| matches!(n.as_str(), "market" | "total" | "benchmark"));
            let ticker = |i: &Item| norm(i.key.rsplit(':').next().unwrap_or(&i.key));
            bench
                .or_else(|| {
                    all.iter()
                        .find(|i| norm(&i.name) == n || norm(&i.key) == n || ticker(i) == n)
                        .copied()
                })
                .or_else(|| {
                    all.iter()
                        .find(|i| !n.is_empty() && norm(&i.name).starts_with(&n))
                        .copied()
                })
                .map(|i| i.key.clone())
                .ok_or_else(|| {
                    let names: Vec<&str> = all.iter().take(40).map(|i| i.name.as_str()).collect();
                    format!("Nothing here is called \"{want}\". There's {}.", names.join(", "))
                })
        })
        .collect()
}

fn day(t: i64) -> String {
    jiff::Timestamp::from_second(t).map_or(String::new(), |t| t.strftime("%Y-%m-%d").to_string())
}

/// What `chart` shows over `period`: its numbers, and what they add up to
/// (`findings`, worked out here so the agent needn't do sums).
pub(super) fn chart_json(set: &Set, chart: Chart, period: Period, state: &ChartState) -> Value {
    if chart == Chart::All {
        let of = |c: &Chart| *c != Chart::Map && *c != Chart::All && (*c != Chart::Contribution || set.parts);
        let all = Chart::ALL.into_iter().filter(of).filter(|c| {
            let m = state.metric;
            *c != Chart::Valuation || set.items.iter().any(|i| i.values.contains_key(&m))
        });
        return json!({"charts": all.map(|c| chart_json(set, c, period, state)).collect::<Vec<_>>()});
    }
    let p = analysis::shown_period(period, Some(chart));
    let bench = set.bench.as_ref();
    let mut o = json!({"chart": chart.name(), "findings": findings(set, chart, p)});
    if chart.uses_period() && chart != Chart::Returns {
        o["period"] = json!(p.label());
    }
    let shown = set.items.iter().take(MOST);
    match chart {
        Chart::Performance => {
            let row = |k: Option<usize>, i: &Item| {
                let line = analysis::rebased(set, i, p);
                let last = line.len().saturating_sub(1);
                let n = POINTS.min(line.len());
                let points: Vec<Value> = (0..n)
                    .map(|j| line[last * j / (n - 1).max(1)])
                    .map(|(t, v)| json!([day(t), round(v)]))
                    .collect();
                let ends = |f: fn(&(i64, f64), &(i64, f64)) -> std::cmp::Ordering| line.iter().copied().max_by(f);
                json!({
                    "name": i.name,
                    "shown": analysis::line_on(state, k, &i.key),
                    "change_pct": round(i.change(p)),
                    "high": ends(|a, b| a.1.total_cmp(&b.1)).map(|(t, v)| json!([day(t), round(v)])),
                    "low": ends(|a, b| b.1.total_cmp(&a.1)).map(|(t, v)| json!([day(t), round(v)])),
                    "points": points,
                })
            };
            o["benchmark"] = json!(bench.map(|b| row(None, b)));
            o["lines"] = shown.enumerate().map(|(k, i)| row(Some(k), i)).collect();
            o["units"] = json!("% from the period's start, [day, %].");
        }
        Chart::Ranking => {
            let mut v = ranked(set, p);
            let market = bench.map(|b| b.change(p));
            if v.len() > MOST {
                v.drain(MOST / 2..v.len() - MOST / 2);
            }
            o["benchmark"] = json!(bench.map(|b| json!({"name": b.name, "change_pct": round(b.change(p))})));
            o["ranked"] = v
                .iter()
                .map(|i| {
                    json!({
                        "name": i.name,
                        "change_pct": round(i.change(p)),
                        "against_benchmark": market.map(|m| round(i.change(p) - m)),
                    })
                })
                .collect();
        }
        Chart::Returns => {
            let row = |i: &Item| {
                let mut r = json!({"name": i.name});
                for p in Period::ALL {
                    r[p.label()] = round(i.change(p));
                }
                r
            };
            o["benchmark"] = json!(bench.map(row));
            o["rows"] = shown.map(row).collect();
            o["units"] = json!("% change per period.");
        }
        Chart::Rotation => {
            let avg = analysis::bench_line(set);
            let mut rows = Vec::new();
            for i in shown {
                let tail = analysis::rrg(&i.history, &avg);
                let Some((x, y)) = tail.last().filter(|_| tail.len() >= 2).copied() else {
                    continue;
                };
                let was = tail[0];
                rows.push(json!({
                    "name": i.name,
                    "quadrant": QUADRANTS[quadrant((x, y))],
                    "strength": round(x),
                    "momentum": round(y),
                    "weeks_ago": {"weeks": tail.len() - 1, "quadrant": QUADRANTS[quadrant(was)], "strength": round(was.0), "momentum": round(was.1)},
                }));
            }
            o["benchmark"] = json!(bench.map(|b| &b.name));
            o["items"] = json!(rows);
            o["units"] = json!("Weekly closes against the benchmark; 100 is even with it.");
        }
        Chart::Correlation => {
            let items: Vec<&Item> = set.items.iter().filter(|i| i.history.len() > 5).take(CORR).collect();
            let lines: Vec<_> = items.iter().map(|i| analysis::period_line(set, i, p)).collect();
            let row = |a: usize| -> Value {
                let of = |b: usize| {
                    if a == b {
                        1.0
                    } else {
                        analysis::correlation_of(lines[a], lines[b])
                    }
                };
                let r: Vec<Value> = (0..items.len()).map(|b| round(of(b))).collect();
                json!({"name": items[a].name, "with": r})
            };
            o["columns"] = items.iter().map(|i| i.name.as_str()).collect();
            o["matrix"] = (0..items.len()).map(row).collect();
            o["units"] = json!(
                "How alike the daily moves were: 1 together, 0 unrelated, -1 opposite. Each row's \"with\" follows columns."
            );
        }
        Chart::Contribution => {
            let mut v = analysis::contributions(set, p);
            v.sort_by(|a, b| b.1.total_cmp(&a.1));
            o["total_pct"] = round(v.iter().map(|x| x.1).sum());
            if v.len() > MOST {
                v.drain(MOST / 2..v.len() - MOST / 2);
            }
            o["parts"] = v
                .iter()
                .map(|(k, c)| json!({"name": set.items[*k].name, "points": round(*c), "change_pct": round(set.items[*k].change(p))}))
                .collect();
            o["units"] = json!("points: percentage points each added to the total move.");
        }
        Chart::Valuation => {
            let m = state.metric;
            let row = |i: &Item| {
                let v = i.values.get(&m).copied().unwrap_or(f64::NAN);
                json!({"name": i.name, "value": round(v), "change_pct": round(i.change(p))})
            };
            o["measure"] = json!(m.name());
            o["rows"] = shown.map(row).collect();
        }
        Chart::Map | Chart::All => {}
    }
    o
}

/// The most and least alike pairs, and each item's average with the rest.
type Alike = (Vec<(f64, String, String)>, Vec<(f64, String)>);

fn alike(set: &Set, p: Period) -> Alike {
    let items: Vec<&Item> = set.items.iter().filter(|i| i.history.len() > 5).take(CORR).collect();
    let lines: Vec<_> = items.iter().map(|i| analysis::period_line(set, i, p)).collect();
    let (mut pairs, mut sums) = (Vec::new(), vec![(0.0, 0.0); items.len()]);
    for a in 0..items.len() {
        for b in 0..a {
            let c = analysis::correlation_of(lines[a], lines[b]);
            if c.is_finite() {
                pairs.push((c, items[b].name.clone(), items[a].name.clone()));
                for k in [a, b] {
                    sums[k] = (sums[k].0 + c, sums[k].1 + 1.0);
                }
            }
        }
    }
    pairs.sort_by(|a, b| b.0.total_cmp(&a.0));
    let each = items.iter().zip(sums).filter(|(_, s)| s.1 > 0.0);
    let mut each: Vec<(f64, String)> = each.map(|(i, s)| (s.0 / s.1, i.name.clone())).collect();
    each.sort_by(|a, b| b.0.total_cmp(&a.0));
    (pairs, each)
}

/// The items by their change over `p`, best first.
fn ranked(set: &Set, p: Period) -> Vec<&Item> {
    let mut v: Vec<&Item> = set.items.iter().filter(|i| i.change(p).is_finite()).collect();
    v.sort_by(|a, b| b.change(p).total_cmp(&a.change(p)));
    v
}

fn names(v: &[&Item]) -> String {
    v.iter().map(|i| i.name.as_str()).collect::<Vec<_>>().join(", ")
}

/// What stands out in a chart, in words, every number worked out.
fn findings(set: &Set, chart: Chart, p: Period) -> Vec<String> {
    let mut f = Vec::new();
    let best = ranked(set, p);
    let (Some(first), Some(last)) = (best.first(), best.last()) else {
        return f;
    };
    let n = best.len();
    let market = set.bench.as_ref().filter(|b| b.change(p).is_finite());
    match chart {
        Chart::Performance | Chart::Ranking => {
            let up = best.iter().filter(|i| i.change(p) > 0.0).count();
            f.push(format!("{up} of {n} rose over {}.", p.label()));
            if let Some(b) = market {
                let ahead = best.iter().filter(|i| i.change(p) > b.change(p)).count();
                f.push(format!("{ahead} of {n} beat {} ({:+.2}%).", b.name, b.change(p)));
            }
            f.push(format!(
                "Best {} ({:+.2}%), worst {} ({:+.2}%): {:.2} points apart.",
                first.name,
                first.change(p),
                last.name,
                last.change(p),
                first.change(p) - last.change(p)
            ));
            if chart == Chart::Performance {
                // How far each has come back from its high in the period.
                let drop = |i: &&Item| {
                    let h = analysis::rebased(set, i, p);
                    let high = h.iter().map(|x| x.1).fold(f64::MIN, f64::max);
                    h.last().map(|l| ((100.0 + l.1) / (100.0 + high) - 1.0) * 100.0)
                };
                let mut v: Vec<(f64, &str)> = best.iter().filter_map(|i| Some((drop(i)?, i.name.as_str()))).collect();
                v.retain(|x| x.0.is_finite());
                v.sort_by(|a, b| b.0.total_cmp(&a.0));
                if let (Some(a), Some(b)) = (v.first(), v.last()) {
                    f.push(format!(
                        "Closest to its high of the period: {} ({:.2}% below). Furthest: {} ({:.2}% below).",
                        a.1, -a.0, b.1, -b.0
                    ));
                }
            }
        }
        Chart::Returns => {
            let tops = Period::ALL.into_iter().filter_map(|p| {
                let i = *ranked(set, p).first()?;
                Some(format!("{} {} ({:+.2}%)", p.label(), i.name, i.change(p)))
            });
            f.push(format!(
                "Best over each period: {}.",
                tops.collect::<Vec<_>>().join(", ")
            ));
            if let Some(b) = &set.bench {
                let every = |ahead: bool| -> Vec<&Item> {
                    let all = |i: &&Item| {
                        Period::ALL
                            .iter()
                            .filter(|p| i.change(**p).is_finite() && b.change(**p).is_finite())
                            .all(|p| {
                                let d = i.change(*p) - b.change(*p);
                                if ahead { d > 0.0 } else { d < 0.0 }
                            })
                    };
                    best.iter().copied().filter(all).collect()
                };
                for (ahead, what) in [(true, "Ahead of"), (false, "Behind")] {
                    let v = every(ahead);
                    if !v.is_empty() {
                        f.push(format!("{what} {} in every period: {}.", b.name, names(&v)));
                    }
                }
            }
            // Turning: the half year says one thing, the last month another.
            let half = (n / 2).max(1);
            let (long, short) = (ranked(set, Period::HalfYear), ranked(set, Period::Month));
            let is_in = |v: &[&Item], i: &Item| v.iter().any(|x| x.key == i.key);
            if long.len() == n && short.len() == n && n >= 4 {
                let moved = |from: &[&Item], to: &[&Item]| -> String {
                    names(&to.iter().copied().filter(|i| is_in(from, i)).collect::<Vec<_>>())
                };
                let better = moved(&long[n - half..], &short[..half]);
                let worse = moved(&long[..half], &short[n - half..]);
                if !better.is_empty() {
                    f.push(format!(
                        "Turning up (lower half over 6M, upper half over 1M): {better}."
                    ));
                }
                if !worse.is_empty() {
                    f.push(format!("Fading (upper half over 6M, lower half over 1M): {worse}."));
                }
            }
        }
        Chart::Rotation => {
            let avg = analysis::bench_line(set);
            let mut by: [Vec<&Item>; 4] = Default::default();
            let mut turned = Vec::new();
            for i in &set.items {
                let tail = analysis::rrg(&i.history, &avg);
                let (Some(a), Some(b)) = (tail.first(), tail.last()) else {
                    continue;
                };
                if tail.len() < 2 {
                    continue;
                }
                let (was, now) = (quadrant(*a), quadrant(*b));
                by[now].push(i);
                if was != now {
                    turned.push(format!("{} {} to {}", i.name, QUADRANTS[was], QUADRANTS[now]));
                }
            }
            for (q, v) in QUADRANTS.iter().zip(&by) {
                if !v.is_empty() {
                    f.push(format!("{q}: {}.", names(v)));
                }
            }
            if !turned.is_empty() {
                f.push(format!("Changed over the last weeks: {}.", turned.join("; ")));
            }
        }
        Chart::Correlation => {
            let (pairs, each) = alike(set, p);
            if pairs.is_empty() {
                return f;
            }
            let mean = pairs.iter().map(|x| x.0).sum::<f64>() / pairs.len() as f64;
            f.push(format!("Average of all pairs: {mean:.2}."));
            let say = |v: &[(f64, String, String)]| {
                v.iter()
                    .map(|(c, a, b)| format!("{a} and {b} ({c:.2})"))
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            f.push(format!("Most alike: {}.", say(&pairs[..pairs.len().min(3)])));
            let least: Vec<_> = pairs.iter().rev().take(3).cloned().collect();
            f.push(format!("Least alike: {}.", say(&least)));
            if let (Some(a), Some(b)) = (each.first(), each.last()) {
                f.push(format!(
                    "Moves most with the rest: {} ({:.2} on average). Most on its own: {} ({:.2}).",
                    a.1, a.0, b.1, b.0
                ));
            }
        }
        Chart::Contribution => {
            let v = analysis::contributions(set, p);
            let total: f64 = v.iter().map(|x| x.1).sum();
            let gross: f64 = v.iter().map(|x| x.1.abs()).sum();
            let mut big = v.clone();
            big.sort_by(|a, b| b.1.abs().total_cmp(&a.1.abs()));
            let top: Vec<String> = big
                .iter()
                .take(3)
                .map(|(k, c)| format!("{} ({c:+.2})", set.items[*k].name))
                .collect();
            if gross > 0.0 && !top.is_empty() {
                let share = big.iter().take(3).map(|x| x.1.abs()).sum::<f64>() / gross * 100.0;
                f.push(format!(
                    "The move of {total:+.2}% came mostly from {}: {share:.0}% of all the movement.",
                    top.join(", ")
                ));
            }
            let (up, down) = v
                .iter()
                .fold((0.0, 0.0), |s: (f64, f64), x| (s.0 + x.1.max(0.0), s.1 + x.1.min(0.0)));
            f.push(format!("Gains added {up:+.2} points, losses {down:+.2}."));
        }
        Chart::Valuation | Chart::Map | Chart::All => {}
    }
    f
}

/// Rotation's corners.
const QUADRANTS: [&str; 4] = ["Leading", "Weakening", "Lagging", "Improving"];

fn quadrant((strength, momentum): (f64, f64)) -> usize {
    match (strength >= 100.0, momentum >= 100.0) {
        (true, true) => 0,
        (true, false) => 1,
        (false, false) => 2,
        (false, true) => 3,
    }
}

/// What a `market_overview` open call sets: `None` is left as it is.
#[derive(Default)]
pub(crate) struct OverPlan {
    pub market: Option<Market>,
    pub period: Option<Period>,
    /// `Some(None)`: the heatmap.
    pub chart: Option<Option<Chart>>,
    /// `Some(None)`: every sector.
    pub sector: Option<Option<String>>,
}

impl App {
    pub(crate) fn overview_plan(&self, a: &Value) -> Result<OverPlan, String> {
        let market = match st(a, "market") {
            "" => None,
            m => Some(Market::from_key(&norm(m).replace("stocks", "")).ok_or("market is us, india or crypto.")?),
        };
        let period = match st(a, "period") {
            "" => None,
            p => Some(Period::from_label(p).ok_or("period is 1D, 1W, 1M, 3M, 6M, YTD or 1Y.")?),
        };
        let chart = match st(a, "chart") {
            "" => None,
            c => {
                Some(match chart_named(c) {
                    Some(Chart::Map) => None,
                    Some(Chart::Valuation) => {
                        return Err("The overview has no valuation chart: its members come without those numbers. A custom index has one.".into());
                    }
                    Some(c) => Some(c),
                    None => {
                        return Err("chart is heatmap, all, performance, leaders, returns, rotation, correlation or contribution.".into());
                    }
                })
            }
        };
        let m = market.unwrap_or(self.overview.market);
        let sector = match st(a, "sector") {
            "" => None,
            s if matches!(norm(s).as_str(), "all" | "none" | "allsectors") => Some(None),
            s => match self.overview.boards.get(&m) {
                Some(b) => Some(Some(sector_named(b, s)?)),
                None => Some(Some(s.to_string())),
            },
        };
        Ok(OverPlan {
            market,
            period,
            chart,
            sector,
        })
    }

    pub(crate) fn tool_overview(&mut self, (chat, request, id): (u64, &str, &Value), a: &Value) -> Option<Value> {
        let plan = match self.overview_plan(a) {
            Ok(p) => p,
            Err(e) => return Some(error(e)),
        };
        let market = plan.market.unwrap_or(self.overview.market);
        let action = norm(st(a, "action"));
        match action.as_str() {
            "close" => {
                let was = self.overview_open();
                self.set_overview(false);
                return Some(match (was, self.covered(crate::desk::Piece::Charts)) {
                    (true, None) => text("The charts are showing again."),
                    (true, Some(why)) => text(format!(
                        "The overview is closed. The charts still aren't in sight: {why}."
                    )),
                    (false, _) if self.on_desk(crate::desk::Piece::Overview) && self.desk_tree().is_some() => {
                        error("On this desk the overview is a panel: desk fold or remove puts it away.")
                    }
                    (false, _) => text("The overview wasn't open."),
                });
            }
            "open" | "show" | "set" => {
                self.overview_apply(&plan);
                if let Err(e) = self.reveal(crate::desk::Piece::Overview) {
                    return Some(error(e));
                }
                // A sector's name and the lines are the board's.
                let lines = ["lines", "show", "hide", "best", "worst"];
                let needs = plan.sector.is_some_and(|s| s.is_some()) || lines.iter().any(|k| a.get(*k).is_some());
                if !needs || self.overview.boards.contains_key(&market) {
                    return Some(self.overview_shown(a));
                }
            }
            "get" => {
                if self.overview.boards.contains_key(&market) {
                    return Some(self.overview_answer(a));
                }
                self.overview_fetch(market);
            }
            _ => return Some(error("action is open, close or get.")),
        }
        // Answered when the board is in, whatever shows by then.
        let mut args = a.clone();
        args["market"] = json!(market.key());
        self.claude.waiting.push(Waiting {
            chat,
            request: request.to_string(),
            id: id.clone(),
            wait: Wait::Overview { market, args },
            since: Instant::now(),
        });
        None
    }

    /// The header's part of an open call.
    fn overview_apply(&mut self, p: &OverPlan) {
        let o = &mut self.overview;
        if let Some(m) = p.market.filter(|m| *m != o.market) {
            o.market = m;
            o.sector = None;
        }
        if let Some(p) = p.period {
            o.period = p;
        }
        if let Some(c) = p.chart {
            o.chart = c;
            o.from_all = false;
        }
        if let Some(s) = &p.sector {
            o.sector.clone_from(s);
        }
        self.save_overview();
    }

    /// The rest of an open call, once its board is in: the sector as the
    /// board spells it, and Performance's lines. Says what shows.
    pub(crate) fn overview_shown(&mut self, a: &Value) -> Value {
        let m = self.overview.market;
        if let Some(b) = self.overview.boards.get(&m).cloned() {
            if let Some(s) = self.overview.sector.clone() {
                match sector_named(&b, &s) {
                    Ok(s) => self.overview.sector = Some(s),
                    Err(e) => {
                        self.overview.sector = None;
                        return error(e);
                    }
                }
            }
            let set = self.market_set(&b);
            let p = analysis::shown_period(self.overview.period, self.overview.chart);
            match line_changes(&set, &self.overview.charts, p, a) {
                Ok(v) => self.overview.charts.shown.extend(v),
                Err(e) => return error(e),
            }
        } else if let Some(e) = self.overview.errors.get(&m) {
            return error(e.clone());
        }
        let o = &self.overview;
        let p = analysis::shown_period(o.period, o.chart);
        let over = if o.chart.is_none_or(Chart::uses_period) {
            format!(", {}", p.label())
        } else {
            String::new()
        };
        text(format!(
            "The overview shows {} ({}){over}: {}{}.{}",
            m.label(),
            m.universe(),
            match o.chart {
                None => "the heatmap".to_string(),
                Some(Chart::All) => "every chart at once".to_string(),
                Some(c) => c.name().to_string(),
            },
            o.sector
                .as_ref()
                .map_or(String::new(), |s| format!(", zoomed into {s}")),
            if p == o.period {
                String::new()
            } else {
                format!(" That chart starts at {}.", p.label())
            }
        ))
    }

    /// A chart's numbers for `get`, whatever is on screen.
    pub(super) fn overview_chart(
        &self,
        b: &Board,
        a: &Value,
        sector: Option<&str>,
        chart: Chart,
        period: Period,
    ) -> Value {
        let set = crate::overview::set_of(b, sector);
        let mut o = chart_json(&set, chart, period, &self.overview.charts);
        o["market"] = json!(b.market.label());
        o["sector"] = json!(sector);
        let keys = match picked(&set, analysis::shown_period(period, Some(chart)), a) {
            Ok(k) => k,
            Err(e) => return error(e),
        };
        if !keys.is_empty() {
            let of: Vec<&str> = set
                .items
                .iter()
                .filter(|i| keys.contains(&i.key))
                .map(|i| i.name.as_str())
                .collect();
            for k in ["lines", "ranked", "rows", "items", "parts", "matrix"] {
                if let Some(v) = o[k].as_array_mut() {
                    v.retain(|r| r["name"].as_str().is_some_and(|n| of.contains(&n)));
                }
            }
        }
        pretty(&o)
    }

    /// What the cursor presses for an open call, in the order it's done.
    pub(super) fn overview_steps(&self, a: &Value) -> Vec<super::cursor::Step> {
        use super::cursor::Step;
        let Ok(p) = self.overview_plan(a) else {
            return Vec::new();
        };
        let o = &self.overview;
        let mut v = Vec::new();
        if !self.overview_shows() {
            v.push(Spot::Bar("overview"));
        }
        let market = p.market.unwrap_or(o.market);
        if market != o.market {
            v.push(Spot::OverMarket);
        }
        let chart = p.chart.unwrap_or(o.chart);
        if chart != o.chart {
            v.push(if chart.is_some() {
                Spot::OverChart
            } else {
                Spot::OverMap
            });
        }
        if let Some(p) = p.period.filter(|p| *p != o.period) {
            v.push(Spot::OverPeriod(p));
        }
        let was = o.sector.as_ref().filter(|_| market == o.market);
        match &p.sector {
            Some(None) if was.is_some() => v.push(Spot::OverBack),
            Some(Some(s)) if was != Some(s) && chart.is_none() => v.push(Spot::sector(s)),
            _ => {}
        }
        if chart == Some(Chart::Performance)
            && let Some(b) = o.boards.get(&market)
        {
            let only = p.sector.clone().unwrap_or(was.cloned());
            let set = crate::overview::set_of(b, only.as_deref());
            let period = analysis::shown_period(p.period.unwrap_or(o.period), chart);
            let on = line_changes(&set, &o.charts, period, a).unwrap_or_default();
            v.extend(on.iter().take(8).map(|(k, _)| Spot::line(k)));
        }
        v.into_iter().map(Step::press).collect()
    }

    /// The cursor pressed `spot` for an open call still under way: that
    /// part of it happens now, the rest with its own press.
    pub(super) fn overview_pressed(&mut self, spot: Spot, a: &Value) {
        let Ok(p) = self.overview_plan(a) else { return };
        let mut now = OverPlan::default();
        match spot {
            Spot::Bar("overview") => return self.set_overview(true),
            Spot::OverMarket => now.market = p.market,
            Spot::OverChart | Spot::OverMap => now.chart = p.chart,
            Spot::OverPeriod(_) => now.period = p.period,
            Spot::OverBack | Spot::OverSector(_) => now.sector = p.sector,
            Spot::OverLine(_) => {
                let Some(b) = self.overview.boards.get(&self.overview.market).cloned() else {
                    return;
                };
                let set = self.market_set(&b);
                let period = analysis::shown_period(p.period.unwrap_or(self.overview.period), Some(Chart::Performance));
                let all = line_changes(&set, &self.overview.charts, period, a).unwrap_or_default();
                let one = all.into_iter().find(|(k, _)| Spot::line(k) == spot);
                self.overview.charts.shown.extend(one);
                return;
            }
            _ => return,
        }
        let market = now.market.is_some();
        self.overview_apply(&now);
        if market && !self.overview.boards.contains_key(&self.overview.market) {
            self.overview_fetch(self.overview.market);
        }
    }

    /// One of the charts over an index's members (`None`: over every index),
    /// as numbers. `None`: the index is gone.
    pub(super) fn index_chart(&mut self, ticker: Option<&str>, chart: Chart, a: &Value) -> Value {
        let set = match ticker {
            Some(t) => self.index_chart_set(t),
            None => Some(self.indices.compare_set()),
        };
        let Some(set) = set.filter(|s| !s.items.is_empty()) else {
            return error("Its members' prices aren't in yet. Try again in a moment.");
        };
        if chart == Chart::Contribution && !set.parts {
            return error("Indices don't add up to one total: contribution is for one index.");
        }
        let period = Period::from_label(st(a, "period")).unwrap_or(self.indices.period);
        let mut state = self.indices.charts.clone();
        let m = norm(st(a, "metric"));
        if let Some(k) = Metric::ALL
            .into_iter()
            .find(|k| !m.is_empty() && norm(k.name()).starts_with(&m))
        {
            state.metric = k;
        }
        let mut o = chart_json(&set, chart, period, &state);
        o["of"] = json!(set.bench.as_ref().map_or("every custom index", |b| &b.name));
        pretty(&o)
    }

    /// `custom_index`'s view: the table, the map or one of the charts.
    pub(super) fn index_view(&mut self, a: &Value) -> Result<(), String> {
        use crate::indices::View;
        let v = st(a, "view");
        if !v.is_empty() {
            self.indices.view = match chart_named(v) {
                _ if norm(v) == "table" => View::Table,
                Some(Chart::Map) => View::Map,
                Some(c) => View::Chart(c),
                None => {
                    return Err("view is table, map, all, performance, leaders, returns, rotation, correlation, valuation or contribution.".into());
                }
            };
            self.indices.from_all = false;
        }
        if let Some(p) = Some(st(a, "period")).filter(|p| !p.is_empty()) {
            self.indices.period = Period::from_label(p).ok_or("period is 1D, 1W, 1M, 3M, 6M, YTD or 1Y.")?;
        }
        let m = norm(st(a, "metric"));
        if !m.is_empty() {
            let k = Metric::ALL
                .into_iter()
                .find(|k| norm(k.name()).starts_with(&m))
                .ok_or_else(|| {
                    format!(
                        "No metric \"{}\". Metrics: {}.",
                        st(a, "metric"),
                        Metric::ALL.map(|k| k.name()).join(", ")
                    )
                })?;
            match self.indices.view {
                View::Chart(Chart::Valuation) => self.indices.charts.metric = k,
                _ => self.indices.metric = k,
            }
        }
        Ok(())
    }
}

/// A sector's name as the board spells it.
pub(super) fn sector_named(b: &Board, s: &str) -> Result<String, String> {
    let n = norm(s);
    let names: Vec<String> = crate::overview::sectors(b, None).into_iter().map(|g| g.0).collect();
    let whole = names.iter().find(|x| norm(x) == n);
    whole
        .or_else(|| names.iter().find(|x| norm(x).starts_with(&n)))
        .cloned()
        .ok_or_else(|| format!("No sector called \"{s}\". Sectors: {}.", names.join(", ")))
}

/// The items a call names: `lines`, the `best` and `worst` so many over
/// the period. Empty: all of them.
fn picked(set: &Set, p: Period, a: &Value) -> Result<Vec<String>, String> {
    let mut only = keys_named(set, &list(a, "lines"))?;
    let v = ranked(set, p);
    let count = |k: &str| a.get(k).and_then(Value::as_u64).unwrap_or(0) as usize;
    let (best, worst) = (count("best").min(v.len()), count("worst").min(v.len()));
    only.extend(v[..best].iter().chain(&v[v.len() - worst..]).map(|i| i.key.clone()));
    Ok(only)
}

/// Performance's lines an open call turns on or off: `lines`, `best` and
/// `worst` show only those (and the market), `show` and `hide` change some.
fn line_changes(set: &Set, state: &ChartState, p: Period, a: &Value) -> Result<Vec<(String, bool)>, String> {
    let named = |k: &str| keys_named(set, &list(a, k));
    let (only, show, hide) = (picked(set, p, a)?, named("show")?, named("hide")?);
    // The market's line stays to compare with, unless only names are given.
    let ranks = ["best", "worst"]
        .iter()
        .any(|k| a.get(*k).is_some_and(|v| !v.is_null()));
    let items = set.items.iter().enumerate().map(|(k, i)| (Some(k), i));
    Ok(set
        .bench
        .iter()
        .map(|b| (None, b))
        .chain(items)
        .filter_map(|(k, i)| {
            let on = analysis::line_on(state, k, &i.key);
            let want = match () {
                _ if hide.contains(&i.key) => false,
                _ if show.contains(&i.key) || only.contains(&i.key) => true,
                _ if k.is_none() && ranks => true,
                _ if !only.is_empty() => false,
                _ => on,
            };
            (want != on).then(|| (i.key.clone(), want))
        })
        .collect())
}
