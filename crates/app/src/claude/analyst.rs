//! The agent's data tools for analysts: bars for any symbol and interval
//! (not only the chart's), a symbol's facts, writing results to a CSV file
//! in the scripts folder (bars, an indicator's values, a strategy's trades,
//! the screener's rows) without passing them through the model, and the
//! Pine debugger's values.

use super::control::{Wait, Waiting, iso, parse_time, st};
use super::tools::{Then, error, pretty, text};
use crate::app::App;
use opentern_core::{Bar, Symbol, Timeframe};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Instant;

/// Hub fetch numbers for the agent's bars (clear of every other user's).
pub const FETCH_BASE: u64 = 1 << 47;

/// The most bars one call fetches or writes.
const MOST_BARS: usize = 20_000;
/// The most rows a call answers with as text (a file takes them all).
const MOST_SHOWN: usize = 1_000;

/// A call that waits for a symbol search: what it does with the symbol.
#[derive(Clone, Debug)]
pub struct DataCall {
    pub req: u64,
    pub kind: &'static str,
    pub args: Value,
}

/// A file in the scripts folder the agent may write: relative, no `..`,
/// ending in `.csv`.
fn csv_path(dir: &std::path::Path, file: &str) -> Result<PathBuf, String> {
    let f = file.trim().replace('\\', "/");
    if f.is_empty() {
        return Err("Give a file name, e.g. exports/btc-daily.csv (in the scripts folder).".into());
    }
    let p = std::path::Path::new(&f);
    if p.is_absolute() || f.starts_with('/') || p.components().any(|c| !matches!(c, std::path::Component::Normal(_))) {
        return Err(
            "The file must be inside the scripts folder: a name like exports/btc.csv, no .. or full path.".into(),
        );
    }
    let f = if f.to_ascii_lowercase().ends_with(".csv") {
        f
    } else {
        format!("{f}.csv")
    };
    Ok(dir.join(f))
}

/// Writes `csv` to `file` in the scripts folder.
fn write_csv(dir: &std::path::Path, file: &str, csv: &str) -> Result<String, String> {
    let path = csv_path(dir, file)?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("Couldn't make the folder: {e}"))?;
    }
    crate::editor::write_whole(&path, csv).map_err(|e| format!("Couldn't write the file: {e}"))?;
    Ok(path
        .strip_prefix(dir)
        .unwrap_or(&path)
        .to_string_lossy()
        .replace('\\', "/"))
}

pub(crate) fn bars_csv(bars: &[Bar]) -> String {
    let mut csv = String::from("time,open,high,low,close,volume\n");
    for b in bars {
        csv.push_str(&format!(
            "{},{},{},{},{},{}\n",
            iso(b.time),
            b.open,
            b.high,
            b.low,
            b.close,
            b.volume
        ));
    }
    csv
}

/// The bars of `bars` in the call's range: from `from` to `to`, at most
/// `count` (from the start of a range, else the latest).
fn in_range(bars: &[Bar], a: &Value, most: usize) -> (usize, usize) {
    let from = a.get("from").and_then(parse_time);
    let to = a.get("to").and_then(parse_time);
    let n = a
        .get("count")
        .and_then(Value::as_u64)
        .map_or(100, |c| c as usize)
        .clamp(1, most);
    let hi = to.map_or(bars.len(), |t| bars.partition_point(|b| b.time <= t));
    let lo = match from {
        Some(f) => bars.partition_point(|b| b.time < f).min(hi),
        None => hi.saturating_sub(n),
    };
    (lo, hi.min(lo + n))
}

/// A time zone, for the agent.
pub(super) fn zone_name(tz: &jiff::tz::TimeZone) -> String {
    tz.iana_name().unwrap_or("the chart's time zone").to_string()
}

/// A table of JSON rows as CSV, columns in the order first seen, those in
/// `names` under that name.
fn rows_csv(rows: &[Value], names: &HashMap<String, String>) -> String {
    let mut cols: Vec<String> = Vec::new();
    for r in rows {
        for k in r.as_object().into_iter().flat_map(|o| o.keys()) {
            if !cols.contains(k) {
                cols.push(k.clone());
            }
        }
    }
    // The symbol first (JSON objects come with their keys sorted).
    if let Some(i) = cols.iter().position(|c| c == "symbol") {
        let c = cols.remove(i);
        cols.insert(0, c);
    }
    let cell = |v: Option<&Value>| match v {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => opentern_engine::quant::export::cell(s),
        Some(Value::Number(n)) => n.to_string(),
        Some(v) => opentern_engine::quant::export::cell(&v.to_string()),
    };
    let head: Vec<String> = cols
        .iter()
        .map(|c| opentern_engine::quant::export::cell(names.get(c).unwrap_or(c)))
        .collect();
    let mut out = head.join(",");
    out.push('\n');
    for r in rows {
        let line: Vec<String> = cols.iter().map(|c| cell(r.get(c))).collect();
        out.push_str(&line.join(","));
        out.push('\n');
    }
    out
}

impl App {
    /// `get_bars` (or `export` of bars) for a symbol or interval other than
    /// the active chart's. `None`: it's the chart's own.
    pub(super) fn bars_elsewhere(&mut self, ctx: (u64, &str, &Value), a: &Value) -> Option<Option<Value>> {
        let sym = st(a, "symbol");
        let tf = match st(a, "timeframe") {
            "" => self.chart.tf,
            t => match Timeframe::parse(t) {
                Some(tf) => tf,
                None => return Some(Some(error(format!("No interval \"{t}\": e.g. 5, 60, 1D, 1W.")))),
            },
        };
        let here = sym.is_empty()
            || sym.eq_ignore_ascii_case(&self.chart.symbol.id)
            || sym.eq_ignore_ascii_case(self.chart.symbol.ticker());
        if here && tf == self.chart.tf {
            return None;
        }
        let mut args = a.clone();
        args["timeframe"] = json!(tf.label());
        if here {
            let s = self.chart.symbol.clone();
            return Some(self.fetch_bars(ctx, s, tf, args));
        }
        Some(self.search_for_data(ctx, sym, "bars", args))
    }

    /// Looks `query` up, then does `kind` with the best match.
    fn search_for_data(
        &mut self,
        ctx: (u64, &str, &Value),
        query: &str,
        kind: &'static str,
        args: Value,
    ) -> Option<Value> {
        self.claude.data_seq += 1;
        let req = self.claude.data_seq;
        self.claude.data_calls.push(DataCall { req, kind, args });
        let r = self.search_then(ctx, query, Then::Data { req });
        if r.is_some() {
            self.claude.data_calls.retain(|c| c.req != req);
        }
        r
    }

    /// A symbol search for a data call came back.
    pub(super) fn data_found(&mut self, ctx: (u64, &str, &Value), req: u64, sym: Option<Symbol>, query: &str) {
        let Some(i) = self.claude.data_calls.iter().position(|c| c.req == req) else {
            return;
        };
        let call = self.claude.data_calls.remove(i);
        let Some(sym) = sym else {
            self.tool_answer(ctx.0, ctx.1, ctx.2, error(format!("Nothing matches \"{query}\".")));
            return;
        };
        let answer = match call.kind {
            "info" => Some(self.symbol_facts(&sym)),
            _ => {
                let tf = Timeframe::parse(st(&call.args, "timeframe")).unwrap_or(self.chart.tf);
                self.fetch_bars(ctx, sym, tf, call.args)
            }
        };
        if let Some(r) = answer {
            self.tool_answer(ctx.0, ctx.1, ctx.2, r);
        }
    }

    /// Asks the hub for `sym`'s bars on `tf`; the call is answered when they
    /// come.
    fn fetch_bars(
        &mut self,
        (chat, request, id): (u64, &str, &Value),
        sym: Symbol,
        tf: Timeframe,
        args: Value,
    ) -> Option<Value> {
        let want = args.get("count").and_then(Value::as_u64).map_or(100, |c| c as usize);
        // Enough to reach back to `from`.
        let back = args
            .get("from")
            .and_then(parse_time)
            .zip(tf.millis())
            .map(|(f, ms)| ((jiff::Timestamp::now().as_millisecond() - f) / ms.max(1)).max(0) as usize + 2)
            .unwrap_or(0);
        let count = want.max(back).clamp(1, MOST_BARS);
        self.claude.fetch_seq += 1;
        let seq = FETCH_BASE + self.claude.fetch_seq;
        self.hub.send(opentern_data::Request::Fetch {
            seq,
            symbol: sym.clone(),
            tf,
            count,
            like: Default::default(),
        });
        self.claude.waiting.push(Waiting {
            chat,
            request: request.to_string(),
            id: id.clone(),
            wait: Wait::Fetch {
                seq,
                symbol: sym.id,
                args,
            },
            since: Instant::now(),
        });
        None
    }

    /// The hub's answer to one of the agent's fetches.
    pub(crate) fn claude_fetched(&mut self, seq: u64, result: Result<Vec<Bar>, String>) {
        self.claude.fetched.insert(seq, result);
    }

    /// The answer to a fetch that came in: the bars as CSV, or written to
    /// the call's file.
    pub(super) fn fetched_answer(&mut self, symbol: &str, args: &Value, result: Result<Vec<Bar>, String>) -> Value {
        let bars = match result {
            Ok(b) if !b.is_empty() => b,
            Ok(_) => return error(format!("{symbol} has no bars on that interval.")),
            Err(e) => return error(format!("Couldn't get {symbol}'s bars: {e}")),
        };
        let file = st(args, "file");
        let most = if file.is_empty() { MOST_SHOWN } else { MOST_BARS };
        let mut a = args.clone();
        if !file.is_empty() && a.get("count").is_none() && a.get("from").is_none() {
            a["count"] = json!(MOST_BARS);
        }
        let (lo, hi) = in_range(&bars, &a, most);
        let mut csv = bars_csv(&bars[lo..hi]);
        if file.is_empty() {
            if args.get("from").and_then(parse_time).is_some_and(|f| bars[0].time > f) {
                csv.push_str(&format!("# history starts at {}\n", iso(bars[0].time)));
            }
            return text(format!("# {symbol} {}\n{csv}", st(args, "timeframe")));
        }
        match self.agent_csv(file, &csv) {
            Ok(f) => text(format!(
                "Wrote {} bars of {symbol} {} to {f} in the scripts folder.{}",
                hi - lo,
                st(args, "timeframe"),
                // (Never a part taken for the whole.)
                match hi - lo == most && bars.len() > most {
                    true => format!(
                        " That's the most one call writes, of {}: from and to give the rest.",
                        bars.len()
                    ),
                    false => String::new(),
                }
            )),
            Err(e) => error(e),
        }
    }

    /// `symbol_info`: what a symbol is, where it trades and when.
    pub(crate) fn tool_symbol_info(&mut self, ctx: (u64, &str, &Value), a: &Value) -> Option<Value> {
        let q = st(a, "symbol");
        if q.is_empty()
            || q.eq_ignore_ascii_case(&self.chart.symbol.id)
            || q.eq_ignore_ascii_case(self.chart.symbol.ticker())
        {
            let s = self.chart.symbol.clone();
            return Some(self.symbol_facts(&s));
        }
        self.search_for_data(ctx, q, "info", a.clone())
    }

    /// A US stock's pre-market, after-hours or overnight price while those
    /// hours are on (no price: nobody traded it yet).
    pub(super) fn extended_json(&self, s: &Symbol) -> Value {
        use opentern_core::calendar::{self, Extended};
        let now = jiff::Timestamp::now().as_millisecond();
        if !calendar::has_extended_hours(s) {
            return Value::Null;
        }
        let on_chart = (self.chart.symbol.id == s.id).then_some(self.chart.extended).flatten();
        let e = on_chart.or_else(|| self.extended.get(&s.id).copied());
        match e.filter(|e| e.fresh(now)) {
            Some(e) => json!({
                "session": e.session.label(),
                "price": crate::format::sound(e.price),
                "change_pct": super::markets::round(e.change()),
            }),
            None if calendar::us_night(now) => json!({"session": Extended::Night.label(), "price": null}),
            None => Value::Null,
        }
    }

    fn symbol_facts(&self, s: &Symbol) -> Value {
        use opentern_core::calendar::Market;
        let market = Market::of(s);
        let now = jiff::Timestamp::now().as_millisecond();
        let session = crate::sessions::market_window(market, now).map(|(open, (o, c), next)| {
            json!({
                "open_now": open,
                "session_opens": iso(o),
                "session_closes": iso(c),
                "next_change": iso(next),
            })
        });
        let on_chart = self.chart.symbol.id == s.id;
        let mut o = json!({
            "symbol": s.id,
            "description": s.description,
            "exchange": s.exchange(),
            "kind": format!("{:?}", s.kind).to_lowercase(),
            "currency": s.currency,
            "tick_size": s.tick_size,
            "min_quantity": (s.min_qty > 0.0).then_some(s.min_qty),
            "timezone": s.timezone,
            "trades_around_the_clock": matches!(market, Market::Crypto),
            "session": session,
            "extended_hours": self.extended_json(s),
            "delayed_minutes": opentern_data::hub::delayed_minutes(s),
        });
        if on_chart && let Some(b) = self.chart.bars.last() {
            o["last_price"] = json!(b.close);
            o["chart_timeframe"] = json!(self.chart.tf.label());
        }
        o["earnings_and_dividends"] = json!(if on_chart {
            "calendar (with no markets) lists this symbol's dividends, splits and earnings"
        } else {
            "open_symbol it first, then calendar lists its dividends, splits and earnings"
        });
        pretty(&o)
    }

    /// Writes `csv` to `file` in the scripts folder; what it replaces is a
    /// past version.
    fn agent_csv(&self, file: &str, csv: &str) -> Result<String, String> {
        let name = write_csv(&self.scripts_dir(), file, csv)?;
        self.past_wrote(&name);
        Ok(name)
    }

    /// `export`: writes data straight to a CSV file in the scripts folder,
    /// without it passing through the chat.
    pub(crate) fn tool_export(&mut self, ctx: (u64, &str, &Value), a: &Value) -> Option<Value> {
        let file = st(a, "file");
        if let Err(e) = csv_path(&self.scripts_dir(), file) {
            return Some(error(e));
        }
        let done = |r: Result<String, String>, what: String| match r {
            Ok(f) => text(format!("Wrote {what} to {f} in the scripts folder.")),
            Err(e) => error(e),
        };
        match st(a, "what") {
            "bars" | "" => {
                if let Some(r) = self.bars_elsewhere(ctx, a) {
                    return r;
                }
                let mut args = a.clone();
                args["timeframe"] = json!(self.chart.tf.label());
                let bars = self.chart.bars.clone();
                let id = self.chart.symbol.id.clone();
                Some(self.fetched_answer(&id, &args, Ok(bars)))
            }
            "indicator" => {
                let Some(uid) = self.find_study(st(a, "name")) else {
                    return Some(error(format!(
                        "Nothing called \"{}\" is on the chart. get_chart lists what is.",
                        st(a, "name")
                    )));
                };
                let mut args = a.clone();
                if args.get("count").is_none() && args.get("from").is_none() {
                    args["count"] = json!(MOST_BARS);
                }
                let (csv, n) = match self.indicator_csv(uid, &args, MOST_BARS) {
                    Ok(x) => x,
                    Err(e) => return Some(error(e)),
                };
                Some(done(
                    self.agent_csv(file, &csv),
                    format!("{n} bars of {}", st(a, "name")),
                ))
            }
            "trades" => match self.strategy_for(a) {
                Some(run) => {
                    let csv = crate::strategy::trades_csv(&run.broker, &self.chart.tz);
                    let n = run.broker.trades.len();
                    let zone = zone_name(&self.chart.tz);
                    let what = format!("{n} trades (a row for each entry and exit, times in {zone})");
                    Some(done(self.agent_csv(file, &csv), what))
                }
                None => Some(error("No strategy on the chart. Add one (add_script_to_chart) first.")),
            },
            "screener" => {
                let r = self.screener_results(usize::MAX);
                let parsed: Value = r["content"][0]["text"]
                    .as_str()
                    .and_then(|t| serde_json::from_str(t).ok())
                    .unwrap_or_default();
                let rows = parsed["rows"].as_array().cloned().unwrap_or_default();
                if rows.is_empty() {
                    return Some(error(
                        "The screener has no rows: run it first (screener with action run).",
                    ));
                }
                // A script's column under the script's name, not "script_2".
                let own = parsed["scripts"].as_array().into_iter().flatten();
                let names = own.map(|s| (st(s, "column").to_string(), st(s, "name").to_string()));
                let names = names.filter(|(_, n)| !n.is_empty()).collect();
                Some(done(
                    self.agent_csv(file, &rows_csv(&rows, &names)),
                    format!("{} screener rows", rows.len()),
                ))
            }
            other => Some(error(format!(
                "Can't export \"{other}\": bars, indicator, trades or screener."
            ))),
        }
    }

    /// An indicator's values on the chart's bars as CSV (time, then each
    /// plot), and how many rows.
    pub(super) fn indicator_csv(&self, uid: u64, a: &Value, most: usize) -> Result<(String, usize), String> {
        let sv = self
            .chart
            .studies
            .iter()
            .find(|s| s.uid == uid)
            .ok_or("That study just went away.")?;
        let meta = sv.meta();
        // Every plot with values (a candle's high, low and close parts too),
        // not bgcolor/barcolor.
        let plots: Vec<usize> = (0..meta.plots.len())
            .filter(|&i| !sv.inst.plot_spec(i).style.colors_only())
            .collect();
        let bars = &self.chart.bars;
        if bars.is_empty() {
            return Err("The chart has no bars yet.".into());
        }
        let (lo, hi) = in_range(bars, a, most);
        let mut csv = String::from("time");
        for &i in &plots {
            csv.push(',');
            csv.push_str(&opentern_engine::quant::export::cell(sv.inst.plot_spec(i).title));
        }
        csv.push('\n');
        for k in lo..hi {
            csv.push_str(&iso(bars[k].time));
            for &i in &plots {
                csv.push(',');
                // A plot shifted forward (Ichimoku's spans) is read where it shows.
                let v = sv
                    .plot_source(i, k, bars.len())
                    .and_then(|src| sv.inst.out.plots.get(i)?.get(src).copied())
                    .filter(|v| v.is_finite());
                if let Some(v) = v {
                    csv.push_str(&v.to_string());
                }
            }
            csv.push('\n');
        }
        Ok((csv, hi - lo))
    }

    /// `debug_script`: runs a Pine script in the debugger over the chart's
    /// bars and answers with its variables, bar by bar.
    pub(crate) fn tool_debug(&mut self, (chat, request, id): (u64, &str, &Value), a: &Value) -> Option<Value> {
        let file = self.script_arg(a);
        if !file.is_empty() {
            let open = self.editor.doc().is_some_and(|d| d.key == file);
            if !open {
                // (Not the file that was in front, when this one can't open.)
                if let Err(e) = self.opened_in_editor(&file) {
                    return Some(error(e));
                }
            }
        }
        let Some(doc) = self.editor.doc() else {
            return Some(error("No script is open in the Editor: give file."));
        };
        if doc.lang != crate::scripting::Lang::Pine {
            return Some(error("The debugger runs Pine scripts only."));
        }
        let key = doc.key.clone();
        self.debug_script();
        self.claude.waiting.push(Waiting {
            chat,
            request: request.to_string(),
            id: id.clone(),
            wait: Wait::Debug {
                file: key,
                args: a.clone(),
            },
            since: Instant::now(),
        });
        None
    }

    /// The debugger's answer, once its run is done.
    pub(super) fn debug_answer(&mut self, file: &str, a: &Value) -> Option<Value> {
        let dbg = &self.editor.debug;
        if dbg.running() {
            return None;
        }
        let Some(t) = dbg.trace.as_ref().filter(|t| t.key == file) else {
            let why = if dbg.status.is_empty() {
                "The debugger didn't run.".to_string()
            } else {
                dbg.status.clone()
            };
            return Some(error(why));
        };
        let wanted = super::control::list(a, "vars");
        let cols: Vec<usize> = (0..t.vars.len())
            .filter(|&i| wanted.is_empty() || wanted.iter().any(|w| w.eq_ignore_ascii_case(&t.vars[i].0)))
            .collect();
        let bars: Vec<Bar> = t
            .times
            .iter()
            .map(|&time| Bar {
                time,
                open: 0.0,
                high: 0.0,
                low: 0.0,
                close: 0.0,
                volume: 0.0,
                quote_volume: None,
            })
            .collect();
        let file_out = st(a, "file_out");
        let most = if file_out.is_empty() { 200 } else { MOST_BARS };
        let mut args = a.clone();
        if args.get("count").is_none() && args.get("from").is_none() {
            args["count"] = json!(if file_out.is_empty() { 20 } else { MOST_BARS });
        }
        let (lo, hi) = in_range(&bars, &args, most);
        let mut csv = String::from("time");
        for &c in &cols {
            csv.push(',');
            csv.push_str(&opentern_engine::quant::export::cell(&t.vars[c].0));
        }
        csv.push('\n');
        for k in lo..hi {
            csv.push_str(&iso(t.times[k]));
            for &c in &cols {
                csv.push(',');
                csv.push_str(&opentern_engine::quant::export::cell(
                    t.values[k].get(c).map_or("", String::as_str),
                ));
            }
            csv.push('\n');
        }
        let error_note = t.error.as_ref().map(|(k, e)| {
            format!(
                "Stopped with an error at {}: {e}\n",
                t.times.get(*k).map_or(String::new(), |&x| iso(x))
            )
        });
        if !file_out.is_empty() {
            return Some(match self.agent_csv(file_out, &csv) {
                Ok(f) => text(format!(
                    "{}Wrote {} bars of {} variables to {f} in the scripts folder.",
                    error_note.unwrap_or_default(),
                    hi - lo,
                    cols.len()
                )),
                Err(e) => error(e),
            });
        }
        let vars: Vec<String> = t.vars.iter().map(|(n, line)| format!("{n} (line {line})")).collect();
        Some(text(format!(
            "{}Variables: {}.\n{csv}",
            error_note.unwrap_or_default(),
            vars.join(", ")
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_stay_in_the_scripts_folder() {
        let dir = std::path::Path::new("/s");
        assert_eq!(csv_path(dir, "exports/btc").unwrap(), dir.join("exports/btc.csv"));
        assert_eq!(csv_path(dir, "a.CSV").unwrap(), dir.join("a.CSV"));
        for bad in ["", "../x.csv", "/etc/x.csv", "a/../../x.csv", "./x.csv"] {
            assert!(csv_path(dir, bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn rows_become_a_table() {
        let rows = vec![
            json!({"symbol": "A", "rsi": 50.5}),
            json!({"symbol": "B,C", "change": -1}),
        ];
        assert_eq!(
            rows_csv(&rows, &HashMap::new()),
            "symbol,rsi,change\nA,50.5,\n\"B,C\",,-1\n"
        );
        let names = [("rsi".to_string(), "RSI (14, 1h)".to_string())].into();
        assert!(rows_csv(&rows, &names).starts_with("symbol,\"RSI (14, 1h)\",change\nA,50.5,\n"));
    }
}
