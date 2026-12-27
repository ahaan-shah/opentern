//! The agent's tools for the Seasonality and Indices tabs: the active
//! chart's monthly returns, and custom indices (list, read the board,
//! make, edit, rebalance, compare, delete, show). Routed from `tools.rs`;
//! slow answers wait in `control::Wait`.

use super::control::{Batch, Wait, Waiting, norm};
use super::tools::{Then, error, pretty, text};
use crate::app::App;
use crate::indices::{IndexDef, Metric, Weighting};
use crate::marks::Mark;
use opentern_core::Symbol;
use serde_json::{Value, json};
use std::time::{Duration, Instant};

/// What a batch of index member lookups is for.
pub struct IndexJob {
    /// The index being changed (its ticker), or a new one.
    pub editing: Option<String>,
    pub name: String,
    pub members: Vec<Symbol>,
    pub weighting: Weighting,
    /// Its logo, if it's to change.
    pub mark: Option<Mark>,
}

/// The logo asked for on top of the one there is: `icon` (a word, or an
/// emoji) and `color`.
fn mark_from(a: &Value, now: &Mark) -> Result<Option<Mark>, String> {
    let (icon, color) = (st(a, "icon").trim(), st(a, "color").trim());
    let mut mark = now.clone();
    let auto = |s: &str| matches!(norm(s).as_str(), "auto" | "automatic" | "default" | "none");
    if auto(icon) {
        (mark.icon, mark.emoji) = (None, None);
    } else if crate::emoji::is_one(icon) {
        (mark.icon, mark.emoji) = (None, Some(icon.to_string()));
    } else if !icon.is_empty() {
        let q = icon.to_lowercase();
        let found = crate::marks::ICONS
            .iter()
            .find(|i| i.0 == q)
            .or_else(|| crate::marks::ICONS.iter().find(|i| i.2.split(' ').any(|w| w == q)));
        let Some(found) = found else {
            let names: Vec<&str> = crate::marks::ICONS.iter().map(|i| i.0).collect();
            return Err(format!("icon is an emoji or one of: {}.", names.join(", ")));
        };
        (mark.icon, mark.emoji) = (Some(found.0.to_string()), None);
    }
    if auto(color) {
        mark.color = None;
    } else if !color.is_empty() {
        let c = super::looks::parse_colour(color).or_else(|| super::looks::parse_colour(&format!("#{color}")));
        mark.color = Some(c.ok_or("color is #RRGGBB, a name like blue or teal, or auto.")?);
    }
    Ok((mark != *now).then_some(mark))
}

/// An index's icon and colour as they show, and whether they were picked.
fn mark_json(d: &crate::indices::IndexDef) -> Value {
    let (m, look) = (&d.mark, d.mark.look(&d.name));
    let icon = m.icon.as_deref().filter(|i| crate::marks::glyph(i).is_some());
    json!({
        "icon": if look.emoji { look.glyph.as_str() } else { icon.unwrap_or(crate::marks::icon_for(&d.name)) },
        "color": format!("#{:02X}{:02X}{:02X}", look.color.r(), look.color.g(), look.color.b()),
        "picked": *m != Mark::default(),
    })
}

fn st<'a>(a: &'a Value, k: &str) -> &'a str {
    a.get(k).and_then(Value::as_str).unwrap_or("")
}

fn strings(a: &Value, k: &str) -> Vec<String> {
    match a.get(k) {
        Some(Value::Array(v)) => v.iter().filter_map(|x| x.as_str()).map(str::to_string).collect(),
        Some(Value::String(s)) => s
            .split(',')
            .map(|x| x.trim().to_string())
            .filter(|x| !x.is_empty())
            .collect(),
        _ => Vec::new(),
    }
}

pub(super) fn round(v: f64) -> Value {
    if v.is_finite() {
        json!((v * 100.0).round() / 100.0)
    } else {
        Value::Null
    }
}

fn weighting(s: &str) -> Option<Weighting> {
    match norm(s).as_str() {
        "freefloat" | "freefloatmarketcap" | "float" => Some(Weighting::FreeFloat),
        "marketcap" | "fullmarketcap" | "cap" => Some(Weighting::MarketCap),
        "equal" | "equalweight" => Some(Weighting::Equal),
        _ => None,
    }
}

fn metrics_json(values: &std::collections::HashMap<Metric, f64>) -> Value {
    let mut m = serde_json::Map::new();
    for k in Metric::ALL {
        let v = values.get(&k).copied().unwrap_or(f64::NAN);
        m.insert(
            k.name().into(),
            if v.is_finite() { json!(k.format(v)) } else { Value::Null },
        );
    }
    Value::Object(m)
}

impl App {
    // ------------------------------------------------------ seasonality

    pub(crate) fn tool_seasonality(&mut self, (chat, request, id): (u64, &str, &Value), a: &Value) -> Option<Value> {
        let year = |k: &str| a.get(k).and_then(Value::as_i64).map(|y| y as i16);
        let (from, to) = (year("from_year"), year("to_year"));
        match self.seasonal_report(from, to) {
            Some(r) => Some(seasonal_answer(r)),
            None => {
                self.claude.waiting.push(Waiting {
                    chat,
                    request: request.to_string(),
                    id: id.clone(),
                    wait: Wait::Seasonal { from, to },
                    since: Instant::now(),
                });
                None
            }
        }
    }

    // --------------------------------------------------- custom indices

    /// An index by its name, ticker or chart id.
    pub(super) fn index_named(&self, name: &str) -> Option<IndexDef> {
        let n = norm(name.strip_prefix(opentern_data::expr::CUSTOM).unwrap_or(name));
        self.indices
            .defs
            .iter()
            .find(|d| norm(&d.name) == n || norm(&d.ticker) == n)
            .cloned()
    }

    fn no_index(&self, name: &str) -> Value {
        let names: Vec<&str> = self.indices.defs.iter().map(|d| d.name.as_str()).collect();
        if names.is_empty() {
            error("There are no custom indices yet. Make one with action create.")
        } else {
            error(format!("No index called \"{name}\". Indices: {}.", names.join(", ")))
        }
    }

    /// One index's board: its own numbers, then every member's.
    pub(crate) fn index_detail(&mut self, ticker: &str) -> Value {
        let Some(def) = self.indices.by_ticker(ticker).cloned() else {
            return error("That index was deleted.");
        };
        let Some(board) = self.index_board(ticker) else {
            return error("That index was deleted.");
        };
        let now = self.index_now(&def.ticker);
        let members: Vec<Value> = board
            .rows
            .iter()
            .map(|r| {
                let mut m = json!({
                    "symbol": r.symbol.id,
                    "name": r.symbol.description,
                    "weight_pct": round(r.weight),
                    "price": round(r.price),
                    "day_change_pct": round(r.change),
                    "market_cap": if r.market_cap.is_finite() { json!(r.market_cap.round()) } else { Value::Null },
                    "metrics": metrics_json(&r.values),
                });
                if let Some(e) = &r.error {
                    m["problem"] = json!(e);
                }
                if !r.included {
                    m["left_out"] = json!(true);
                }
                if let Some((a, b, capped)) = r.history {
                    m["prices_since"] = json!(crate::indices::day_label(a));
                    m["history_years"] = json!(round((b - a) as f64 / 86_400_000.0 / 365.25));
                    if capped {
                        m["older_prices_not_fetched"] = json!(true);
                    }
                }
                m
            })
            .collect();
        let mut out = json!({
            "name": def.name,
            "symbol": def.id(),
            "method": crate::indices::method_note(&def),
            "value": round(now.map_or(board.value, |n| n.0)),
            "day_change_pct": round(now.map_or(board.change, |n| n.1)),
            "metrics": metrics_json(&board.index),
            "members": members,
        });
        if let Some((a, _, _)) = board.history {
            out["starts"] = json!(crate::indices::day_label(a));
        }
        if board.waiting > 0 || def.pending || !def.ready() {
            out["still_loading"] = json!(format!(
                "{} of {} members' data is still coming in; weights and numbers may change.",
                board.waiting,
                def.members.len()
            ));
        }
        pretty(&out)
    }

    /// Whether an index's board has everything it asked for.
    pub(crate) fn index_settled(&mut self, ticker: &str, rebalance: bool) -> bool {
        self.indices_want();
        let Some(def) = self.indices.by_ticker(ticker).cloned() else {
            return true;
        };
        if rebalance && self.rebalance_running(&def) {
            return false;
        }
        let waiting = self.index_board(ticker).map_or(0, |b| b.waiting);
        waiting == 0 && !self.indices.catching_up(&def) && !def.pending && (def.ready() || def.members.is_empty())
    }

    /// An index's board, or the chart of it `args` asks for.
    pub(crate) fn index_answer(&mut self, ticker: &str, args: &Value) -> Option<Value> {
        Some(match index_chart(args) {
            Some(c) => self.index_chart(Some(ticker), c, args),
            None => self.index_detail(ticker),
        })
    }

    fn wait_index(&mut self, (chat, request, id): (u64, &str, &Value), ticker: &str, rebalance: bool) -> Option<Value> {
        if self.index_settled(ticker, rebalance) {
            return Some(self.index_detail(ticker));
        }
        self.claude.waiting.push(Waiting {
            chat,
            request: request.to_string(),
            id: id.clone(),
            wait: Wait::Index {
                ticker: ticker.to_string(),
                rebalance,
                note: String::new(),
                args: Value::Null,
            },
            since: Instant::now(),
        });
        None
    }

    pub(crate) fn tool_custom_index(&mut self, ctx: (u64, &str, &Value), a: &Value) -> Option<Value> {
        let action = norm(st(a, "action"));
        let name = st(a, "name");
        let def = self.index_named(name);
        Some(match action.as_str() {
            "list" => {
                let defs = self.indices.defs.clone();
                let list: Vec<Value> = defs
                    .iter()
                    .map(|d| {
                        let now = self.index_now(&d.ticker);
                        json!({
                            "name": d.name,
                            "symbol": d.id(),
                            "weighting": d.weighting.name(),
                            "members": d.members.iter().map(|m| m.id.clone()).collect::<Vec<_>>(),
                            "left_out": d.off,
                            "logo": mark_json(d),
                            "value": round(now.map_or(f64::NAN, |n| n.0)),
                            "day_change_pct": round(now.map_or(f64::NAN, |n| n.1)),
                        })
                    })
                    .collect();
                if list.is_empty() {
                    text("There are no custom indices yet.")
                } else {
                    pretty(&json!(list))
                }
            }
            "get" => match def {
                Some(d) if index_chart(a).is_some() => {
                    if self.index_settled(&d.ticker, false) {
                        return self.index_answer(&d.ticker, a);
                    }
                    let mut r = self.wait_index(ctx, &d.ticker, false);
                    if let Some(Waiting {
                        wait: Wait::Index { args, .. },
                        ..
                    }) = self.claude.waiting.last_mut()
                    {
                        *args = a.clone();
                        r = None;
                    }
                    return r;
                }
                Some(d) => return self.wait_index(ctx, &d.ticker, false),
                None => self.no_index(name),
            },
            "compare" if let Some(c) = index_chart(a) => {
                self.indices_want();
                self.index_chart(None, c, a)
            }
            "compare" => {
                self.indices_want();
                let defs = self.indices.defs.clone();
                let rows: Vec<Value> = defs
                    .iter()
                    .filter_map(|d| {
                        let b = self.index_board(&d.ticker)?;
                        let now = self.index_now(&d.ticker);
                        Some(json!({
                            "name": d.name,
                            "symbol": d.id(),
                            "members": d.members.len(),
                            "value": round(now.map_or(b.value, |n| n.0)),
                            "day_change_pct": round(now.map_or(b.change, |n| n.1)),
                            "total_market_cap": if b.total_cap > 0.0 { json!(b.total_cap.round()) } else { Value::Null },
                            "metrics": metrics_json(&b.index),
                            "still_loading": b.waiting > 0,
                        }))
                    })
                    .collect();
                if rows.is_empty() {
                    text("There are no custom indices yet.")
                } else {
                    pretty(&json!(rows))
                }
            }
            "create" => {
                if name.trim().is_empty() {
                    return Some(error("create needs a \"name\"."));
                }
                if def.is_some() {
                    return Some(error(format!(
                        "There's already an index called \"{name}\". Use action edit to change it."
                    )));
                }
                let symbols = strings(a, "symbols");
                if symbols.is_empty() {
                    return Some(error("create needs \"symbols\", e.g. [\"NSE:MARUTI\", \"NSE:M&M\"]."));
                }
                let w = match st(a, "weighting") {
                    "" => Weighting::default(),
                    s => match weighting(s) {
                        Some(w) => w,
                        None => return Some(error("weighting is free_float, market_cap or equal.")),
                    },
                };
                let job = IndexJob {
                    editing: None,
                    name: name.trim().to_string(),
                    members: Vec::new(),
                    weighting: w,
                    mark: match mark_from(a, &Mark::default()) {
                        Ok(m) => m,
                        Err(e) => return Some(error(e)),
                    },
                };
                return self.index_lookups(ctx, symbols, job);
            }
            "edit" => {
                let Some(d) = def else {
                    return Some(self.no_index(name));
                };
                let w = match st(a, "weighting") {
                    "" => d.weighting,
                    s => match weighting(s) {
                        Some(w) => w,
                        None => return Some(error("weighting is free_float, market_cap or equal.")),
                    },
                };
                let replace = strings(a, "symbols");
                let add = strings(a, "add");
                let mut members = if replace.is_empty() {
                    d.members.clone()
                } else {
                    Vec::new()
                };
                let mut missing = Vec::new();
                for r in strings(a, "remove") {
                    let (before, n) = (members.len(), norm(&r));
                    members.retain(|m| norm(&m.id) != n && norm(m.ticker()) != n);
                    if members.len() == before {
                        missing.push(r.clone());
                    }
                }
                let new_name = st(a, "new_name").trim();
                let job = IndexJob {
                    editing: Some(d.ticker.clone()),
                    name: if new_name.is_empty() {
                        d.name.clone()
                    } else {
                        new_name.to_string()
                    },
                    members,
                    weighting: w,
                    mark: match mark_from(a, &d.mark) {
                        Ok(m) => m,
                        Err(e) => return Some(error(e)),
                    },
                };
                let lookups: Vec<String> = replace.into_iter().chain(add).collect();
                if !lookups.is_empty() {
                    return self.index_lookups(ctx, lookups, job);
                }
                if job.members.is_empty() {
                    return Some(error("An index needs at least one member."));
                }
                // Only its logo: the board and the chart stay as they are.
                if missing.is_empty() && job.members == d.members && w == d.weighting && job.name == d.name {
                    return Some(match job.mark {
                        Some(m) => {
                            self.mark_index(&d.ticker, m);
                            let d = self.indices.by_ticker(&d.ticker).unwrap_or(&d);
                            text(format!("{}'s logo now: {}.", d.name, mark_json(d)))
                        }
                        None => text(format!("{} is that way already.", d.name)),
                    });
                }
                let ticker = self.upsert_index(job.editing.as_deref(), &job.name, job.members, job.weighting);
                if let Some(m) = job.mark {
                    self.mark_index(&ticker, m);
                }
                let mut msg = format!("{} is saved; the weights update once the data is in.", job.name);
                if !missing.is_empty() {
                    msg.push_str(&format!(" Not a member: {}.", missing.join(", ")));
                }
                text(msg)
            }
            "include" | "exclude" => {
                let Some(d) = def else {
                    return Some(self.no_index(name));
                };
                let want = action == "include";
                let mut missing = Vec::new();
                for x in strings(a, "symbols") {
                    let n = norm(&x);
                    let Some(m) = d.members.iter().find(|m| norm(&m.id) == n || norm(m.ticker()) == n) else {
                        missing.push(x);
                        continue;
                    };
                    let id = m.id.clone();
                    let on = self.indices.by_ticker(&d.ticker).is_some_and(|d| d.includes(&id));
                    if on != want && !self.toggle_member(&d.ticker, &id) {
                        return Some(error("At least one member has to stay in the index."));
                    }
                }
                if !missing.is_empty() {
                    return Some(error(format!("Not a member: {}.", missing.join(", "))));
                }
                return self.wait_index(ctx, &d.ticker, false);
            }
            "rebalance" => match def {
                Some(d) => {
                    self.rebalance_index(&d.ticker);
                    return self.wait_index(ctx, &d.ticker, true);
                }
                None => self.no_index(name),
            },
            "delete" => match def {
                Some(d) => {
                    self.delete_index(&d.ticker);
                    text(format!("Deleted {}.", d.name))
                }
                None => self.no_index(name),
            },
            "open" | "show" => {
                if let Err(e) = self.index_view(a) {
                    return Some(error(e));
                }
                let compare = name.is_empty() || norm(name) == "compare";
                if compare && self.indices.defs.len() < 2 {
                    return Some(error("Compare needs two indices or more."));
                }
                if !compare && def.is_none() {
                    return Some(self.no_index(name));
                }
                if let Err(e) = self.reveal(crate::desk::Piece::Tab(crate::shell::Tab::Indices)) {
                    return Some(error(e));
                }
                if compare {
                    self.indices.compare = true;
                    return Some(text("The Indices tab shows every index side by side."));
                }
                let Some(d) = def else {
                    return Some(self.no_index(name));
                };
                self.indices.compare = false;
                self.indices.open = Some(d.ticker.clone());
                if d.ready() {
                    self.open_symbol_synced(d.symbol());
                } else {
                    self.indices.chart_when_ready = Some(d.ticker.clone());
                }
                text(format!("{} is on the board and the chart ({}).", d.name, d.id()))
            }
            _ => error("action is list, get, compare, create, edit, rebalance, delete or open."),
        })
    }

    /// Looks up an index's new members, then saves it (`index_found`).
    fn index_lookups(
        &mut self,
        (chat, request, id): (u64, &str, &Value),
        symbols: Vec<String>,
        job: IndexJob,
    ) -> Option<Value> {
        self.claude.batch_seq += 1;
        let b = self.claude.batch_seq;
        self.claude.batches.insert(
            b,
            Batch {
                chat,
                request: request.to_string(),
                id: id.clone(),
                left: symbols.len(),
                added: Vec::new(),
                missed: Vec::new(),
                index: Some(job),
            },
        );
        for s in symbols {
            self.search_then((chat, request, id), &s, Then::Index { batch: b });
        }
        None
    }

    /// One index member lookup came back.
    pub(crate) fn index_found(&mut self, batch: u64, query: &str, found: Option<Symbol>) {
        let Some(b) = self.claude.batches.get_mut(&batch) else {
            return;
        };
        b.left = b.left.saturating_sub(1);
        match found {
            Some(s) => {
                b.added.push(s.id.clone());
                if let Some(job) = &mut b.index
                    && !job.members.iter().any(|m| m.id == s.id)
                {
                    job.members.push(s);
                }
            }
            None => b.missed.push(query.to_string()),
        }
        if b.left > 0 {
            return;
        }
        let Some(b) = self.claude.batches.remove(&batch) else {
            return;
        };
        let Some(job) = b.index else {
            return;
        };
        let missed = if b.missed.is_empty() {
            String::new()
        } else {
            format!(" No match for: {}.", b.missed.join(", "))
        };
        if job.members.is_empty() {
            let r = error(format!("No members found, so nothing was saved.{missed}"));
            self.tool_answer(b.chat, &b.request, &b.id, r);
            return;
        }
        let made = job.editing.is_none();
        let ticker = self.upsert_index(job.editing.as_deref(), &job.name, job.members, job.weighting);
        if let Some(m) = job.mark {
            self.mark_index(&ticker, m);
        }
        self.agent_shows_index(b.chat, made);
        // Answer with the board once prices and share counts are in.
        self.claude.waiting.push(Waiting {
            chat: b.chat,
            request: b.request,
            id: b.id,
            wait: Wait::Index {
                ticker,
                rebalance: false,
                note: format!("Saved.{missed}"),
                args: Value::Null,
            },
            since: Instant::now(),
        });
    }
}

/// The chart a `view` names (the table and the map have no numbers of
/// their own).
fn index_chart(a: &Value) -> Option<crate::analysis::Chart> {
    super::charts::chart_named(st(a, "view")).filter(|c| *c != crate::analysis::Chart::Map)
}

pub(crate) fn seasonal_answer(r: Result<Value, String>) -> Value {
    match r {
        Ok(v) => pretty(&v),
        Err(e) => error(e),
    }
}

/// How long an index's board may take before the agent gets what's there.
pub const INDEX_WAIT: Duration = Duration::from_secs(90);

// ------------------------------------------------------ market overview

impl App {
    pub(crate) fn overview_answer(&self, a: &Value) -> Value {
        use crate::overview::{sectors, weighted};
        use opentern_data::overview::{Market, Period, Sizing};
        let market = Market::from_key(&norm(st(a, "market")).replace("stocks", "")).unwrap_or(self.overview.market);
        let period = Period::from_label(st(a, "period")).unwrap_or(self.overview.period);
        let Some(b) = self.overview.boards.get(&market) else {
            return error(
                self.overview
                    .errors
                    .get(&market)
                    .cloned()
                    .unwrap_or_else(|| format!("{} is still loading. Try again in a moment.", market.label())),
            );
        };
        let sector = match st(a, "sector") {
            "" | "all" => None,
            s => match super::charts::sector_named(b, s) {
                Ok(s) => Some(s),
                Err(e) => return error(e),
            },
        };
        if let Some(c) = super::charts::chart_named(st(a, "chart"))
            && c != crate::analysis::Chart::Map
        {
            return self.overview_chart(b, a, sector.as_deref(), c, period);
        }
        let top = a.get("top").and_then(Value::as_u64).unwrap_or(10).clamp(1, 50) as usize;
        let groups = sectors(b, sector.as_deref());
        let total: f64 = groups.iter().map(|g| g.1).sum();
        let row = |m: &opentern_data::overview::Member| {
            json!({
                "symbol": m.symbol.id,
                "name": m.name,
                "sector": m.sector,
                "price": round(m.price),
                "change_pct": round(m.change(period)),
                "market_cap": if m.cap.is_finite() { json!(m.cap.round()) } else { Value::Null },
                // Pre-market, after hours or overnight (US): the price and change
                // from the last regular close; price and change_pct stay
                // on the regular session.
                "extended_hours": m.ext.filter(|e| e.fresh(jiff::Timestamp::now().as_millisecond())).map_or(Value::Null, |e| json!({
                    "session": e.session.label(),
                    "price": round(e.price),
                    "change_pct": round(e.change()),
                })),
            })
        };
        let mut all: Vec<&opentern_data::overview::Member> =
            groups.iter().flat_map(|g| g.2.iter().map(|(m, _)| *m)).collect();
        all.sort_by(|x, y| y.cap.total_cmp(&x.cap));
        let largest: Vec<Value> = all.iter().take(top).map(|m| row(m)).collect();
        let mut moved: Vec<&&opentern_data::overview::Member> =
            all.iter().filter(|m| m.change(period).is_finite()).collect();
        moved.sort_by(|x, y| y.change(period).total_cmp(&x.change(period)));
        let gainers: Vec<Value> = moved.iter().take(top).map(|m| row(m)).collect();
        let losers: Vec<Value> = moved.iter().rev().take(top).map(|m| row(m)).collect();
        let sectors_json: Vec<Value> = groups
            .iter()
            .map(|(name, w, members)| {
                json!({
                    "sector": name,
                    "members": members.len(),
                    "share_pct": round(w / total * 100.0),
                    "change_pct": round(weighted(members, period, b.sizing)),
                })
            })
            .collect();
        pretty(&json!({
            "market": market.label(),
            "universe": market.universe(),
            "period": period.label(),
            "sector": sector,
            "sized_by": match b.sizing {
                Sizing::MarketCap => "market cap",
                Sizing::Volume => "24h volume (market caps didn't load)",
                Sizing::Equal => "equal (market caps didn't load)",
            },
            "currency": b.currency,
            "members": all.len(),
            "market_change_pct": round(weighted(&groups.iter().flat_map(|g| g.2.iter().copied()).collect::<Vec<_>>(), period, b.sizing)),
            "sectors": sectors_json,
            "largest": largest,
            "gainers": gainers,
            "losers": losers,
            "units": "change_pct is a percentage (1.5 means 1.5%); share_pct is the sector's share of the map's total size.",
        }))
    }
}
