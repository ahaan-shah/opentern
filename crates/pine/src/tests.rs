//! Language semantics, end to end: source in, values per bar out.

use crate::{Env, compile};
use opentern_core::{Bar, Timeframe, Unit};
use opentern_series::study::{Inputs, Instance, Value};

fn bars(n: usize) -> Vec<Bar> {
    (0..n)
        .map(|i| {
            let x = i as f64;
            let c = 100.0 + (x * 0.7).sin() * 3.0 + x * 0.1;
            Bar {
                time: 1_600_000_000_000 + i as i64 * 3_600_000,
                open: c - 0.5,
                high: c + 1.0,
                low: c - 1.0,
                close: c,
                quote_volume: None,
                volume: 1000.0 + x,
            }
        })
        .collect()
}

const H1: Timeframe = Timeframe::new(1, Unit::Hour);

/// Runs `body` (after an `indicator` line) and returns every plot.
fn run(body: &str, n: usize) -> Vec<Vec<f64>> {
    let src = format!("//@version=6\nindicator(\"T\")\n{body}");
    let s = compile(&src, "t.pine", Env::default()).unwrap_or_else(|e| panic!("{e}\n{src}"));
    let mut st = s.study(&Inputs::default());
    let out = st.run(&bars(n), H1);
    if let Some(e) = st.error() {
        panic!("runtime: {e}");
    }
    out.plots
}

fn plot(body: &str, n: usize) -> Vec<f64> {
    run(body, n).remove(0)
}

fn err(body: &str) -> crate::Error {
    let src = format!("//@version=6\nindicator(\"T\")\n{body}");
    match compile(&src, "t.pine", Env::default()) {
        Err(e) => e,
        Ok(s) => {
            let mut st = s.study(&Inputs::default());
            st.run(&bars(5), H1);
            st.error().cloned().expect("an error")
        }
    }
}

#[test]
fn var_persists_and_plain_vars_restart() {
    assert_eq!(plot("var c = 0\nc += 1\nplot(c)", 4), vec![1.0, 2.0, 3.0, 4.0]);
    assert_eq!(plot("c = 0\nc += 1\nplot(c)", 3), vec![1.0, 1.0, 1.0]);
    assert_eq!(plot("plot(bar_index)", 3), vec![0.0, 1.0, 2.0]);
}

#[test]
fn history_of_variables_and_expressions() {
    let v = plot("x = bar_index * 2\nplot(x[1])", 4);
    assert!(v[0].is_nan());
    assert_eq!(&v[1..], &[0.0, 2.0, 4.0]);
    let v = plot("plot((bar_index + 1)[2])", 4);
    assert_eq!(v[2], 1.0);
    let v = plot("plot(close[1] - close[1])", 3);
    assert!(v[0].is_nan() && v[1] == 0.0);
    // Self-referencing history through :=
    let v = plot("s = 0.0\ns := nz(s[1]) + 1\nplot(s)", 4);
    assert_eq!(v, vec![1.0, 2.0, 3.0, 4.0]);
    // Dynamic offsets
    let v = plot("k = bar_index % 2\nplot(bar_index[k])", 4);
    assert_eq!(v, vec![0.0, 0.0, 2.0, 2.0]);
}

#[test]
fn each_call_site_has_its_own_state() {
    let p = run(
        "f(x) =>\n    var n = 0\n    n += 1\n    ta.sma(x, 2) + n * 0\ng() =>\n    var n = 0\n    n += 1\n    n\n\
         plot(f(close))\nplot(f(open))\nplot(g())\nplot(g() + g())",
        4,
    );
    let b = bars(4);
    assert!(p[0][0].is_nan());
    assert!((p[0][1] - (b[0].close + b[1].close) / 2.0).abs() < 1e-12);
    assert!((p[1][1] - (b[0].open + b[1].open) / 2.0).abs() < 1e-12);
    assert_eq!(p[2], vec![1.0, 2.0, 3.0, 4.0]);
    // Two call sites, two counters.
    assert_eq!(p[3], vec![2.0, 4.0, 6.0, 8.0]);
}

#[test]
fn function_locals_have_history_only_when_called() {
    // f runs on even bars only; x[1] inside it is the previous call's value.
    let v = plot(
        "f() =>\n    x = bar_index\n    x[1]\nr = bar_index % 2 == 0 ? f() : na\nplot(r)",
        7,
    );
    assert!(v[0].is_nan() && v[1].is_nan());
    assert_eq!(v[2], 0.0);
    assert_eq!(v[4], 2.0);
    assert_eq!(v[6], 4.0);
}

#[test]
fn control_flow() {
    let v = plot(
        "s = 0\nfor i = 0 to 10\n    if i == 3\n        continue\n    if i > 5\n        break\n    s += i\nplot(s)",
        1,
    );
    assert_eq!(v[0], 12.0);
    assert_eq!(plot("s = 0\nfor i = 3 to 1\n    s := s * 10 + i\nplot(s)", 1)[0], 321.0);
    assert_eq!(plot("s = 0.0\nfor i = 0 to 1 by 0.25\n    s += i\nplot(s)", 1)[0], 2.5);
    assert_eq!(plot("n = 0\nwhile n < 7\n    n += 2\nplot(n)", 1)[0], 8.0);
    let v = plot(
        "x = if bar_index == 0\n    10\nelse if bar_index == 1\n    20\nelse\n    30\nplot(x)",
        3,
    );
    assert_eq!(v, vec![10.0, 20.0, 30.0]);
    let v = plot(
        "y = switch bar_index\n    0 => 5\n    1 => 6\n    => 7\nz = switch\n    bar_index > 1 => 1\n    => 0\nplot(y * 10 + z)",
        3,
    );
    assert_eq!(v, vec![50.0, 60.0, 71.0]);
    let v = plot("x = if false\n    1\nplot(na(x) ? -1 : x)", 1);
    assert_eq!(v[0], -1.0);
}

#[test]
fn laziness_follows_the_version() {
    // v6: `and` doesn't evaluate its right side when the left is false, so
    // the counter in f() only moves on odd bars.
    let body = "var c = 0\nf() =>\n    c2 = 1\n    c2\nn = 0\ncount() =>\n    var k = 0\n    k += 1\n    k\n\
                b = bar_index % 2 == 1 and count() > 0\nplot(count())";
    let v = plot(body, 4);
    // The second call site counts every bar.
    assert_eq!(v, vec![1.0, 2.0, 3.0, 4.0]);
    let lazy = plot(
        "count() =>\n    var k = 0\n    k += 1\n    k\nx = bar_index % 2 == 1 and count() > 0 ? 1 : 0\nv = 0\nplot(ta.cum(x))",
        4,
    );
    assert_eq!(lazy, vec![0.0, 1.0, 1.0, 2.0]);
    // Ternaries only evaluate the chosen side: the sma only sees odd bars.
    let v = plot("plot(bar_index % 2 == 1 ? ta.sma(bar_index, 2) : na)", 6);
    assert!(v[1].is_nan());
    assert_eq!(v[3], 2.0);
    assert_eq!(v[5], 4.0);
}

#[test]
fn tuples_and_functions() {
    let p = run("f(a) =>\n    [a, a * 2]\n[x, y] = f(bar_index)\nplot(x)\nplot(y)", 3);
    assert_eq!(p[1], vec![0.0, 2.0, 4.0]);
    let p = run("[m, s, h] = ta.macd(close, 3, 5, 2)\nplot(h)\nplot(m - s)", 30);
    for (a, b) in p[0].iter().zip(&p[1]) {
        assert!(a.is_nan() && b.is_nan() || (a - b).abs() < 1e-12);
    }
    assert_eq!(plot("f(x, k = 3) => x * k\nplot(f(2) + f(2, k = 1))", 1)[0], 8.0);
}

#[test]
fn values_and_na() {
    assert_eq!(plot("plot(nz(na, 5) + nz(close[1]) * 0)", 1)[0], 5.0);
    assert_eq!(plot("plot(na(close[1]) ? 1 : 0)", 2), vec![1.0, 0.0]);
    assert_eq!(plot("plot(7 / 2)", 1)[0], 3.5);
    assert_eq!(plot("plot(7 % 3)", 1)[0], 1.0);
    assert!(plot("plot(1 / 0)", 1)[0].is_nan());
    assert!(plot("plot(close / (close - close))", 1)[0].is_nan());
    assert_eq!(plot("plot(math.max(1, 5, 3) + math.min(2, -1))", 1)[0], 4.0);
    assert_eq!(plot("plot(math.round(2.5) + math.round(1.234, 2))", 1)[0], 3.0 + 1.23);
    assert_eq!(plot("plot(int(3.9) + int(-3.9))", 1)[0], 0.0);
    assert_eq!(plot("plot(color.r(color.new(#102030, 50)))", 1)[0], 16.0);
    assert_eq!(plot("plot(color.t(color.new(color.red, 70)))", 1)[0], 70.0);
}

#[test]
fn strings() {
    assert_eq!(plot("plot(str.length(\"abc\" + str.tostring(12)))", 1)[0], 5.0);
    // na adds nothing to a string (checked on TradingView: "[5.22]").
    assert_eq!(
        plot(
            "plot(str.length(\"[\" + str.tostring(5.22) + (false ? \" %\" : na) + \"]\"))",
            1
        )[0],
        6.0
    );
    assert_eq!(plot("string s = na\nplot(str.length(s + \"ab\"))", 1)[0], 2.0);
    assert_eq!(plot("plot(str.tonumber(\"1.5\") * 2)", 1)[0], 3.0);
    assert_eq!(
        plot("plot(str.contains(str.upper(\"pine\"), \"IN\") ? 1 : 0)", 1)[0],
        1.0
    );
    assert_eq!(plot("plot(str.pos(\"hello\", \"l\"))", 1)[0], 2.0);
    assert_eq!(
        plot(
            "s = str.format(\"{0}-{1,number,#.0}\", \"a\", 2.26)\nplot(s == \"a-2.3\" ? 1 : 0)",
            1
        )[0],
        1.0
    );
    assert_eq!(
        plot("plot(str.substring(\"abcdef\", 1, 3) == \"bc\" ? 1 : 0)", 1)[0],
        1.0
    );
    // A tab typed inside a string stays one tab (issue #133); one in the
    // indentation still counts as four spaces.
    assert_eq!(plot("plot(str.length(\"a\tb\"))", 1)[0], 3.0);
    assert_eq!(plot("s = \"\"\"a\tb\n\tc\"\"\"\nplot(str.length(s))", 1)[0], 6.0);
    assert_eq!(plot("f(x) =>\n\tx * 2\nplot(f(3))", 1)[0], 6.0);
}

#[test]
fn time_and_timeframe() {
    // 2020-09-13 12:26:40 UTC is the first bar.
    let p = run(
        "plot(year)\nplot(month)\nplot(dayofmonth)\nplot(hour)\nplot(dayofweek)",
        1,
    );
    assert_eq!(
        (p[0][0], p[1][0], p[2][0], p[3][0], p[4][0]),
        (2020.0, 9.0, 13.0, 12.0, 1.0)
    );
    assert_eq!(
        plot("plot(timeframe.isintraday ? timeframe.multiplier : -1)", 1)[0],
        60.0
    );
    assert_eq!(
        plot("plot(timestamp(2020, 1, 2, 0, 0) - timestamp(2020, 1, 1, 0, 0))", 1)[0],
        86_400_000.0
    );
}

#[test]
fn inputs_become_settings() {
    let src = "//@version=5\nindicator(\"Inp\", overlay = true)\nlen = input.int(14, \"Length\", minval = 1, maxval = 50)\n\
               src = input.source(close, \"Source\")\nmode = input.string(\"A\", \"Mode\", options = [\"A\", \"B\"])\n\
               on = input.bool(true, \"Show\")\nc = input.color(#FF0000, \"Colour\")\nplot(on and mode == \"B\" ? ta.sma(src, len) : src, color = c)";
    let s = compile(src, "inp.pine", Env::default()).unwrap();
    let m = s.meta();
    assert_eq!(m.id, "pine:inp.pine");
    assert_eq!(m.name, "Inp");
    let ids: Vec<&str> = m.inputs.iter().map(|i| i.id).collect();
    assert_eq!(ids, vec!["length", "source", "mode", "show", "colour"]);
    assert!(matches!(
        m.inputs[0].kind,
        opentern_series::study::InputKind::Int { min: 1, max: 50, .. }
    ));
    assert_eq!(m.plots[0].colors[0].1.0, 0xFF0000FF);
    let b = bars(30);
    let mut inputs = m.default_inputs();
    let base = s.study(&inputs).run(&b, H1);
    assert_eq!(base.plots[0][20], b[20].close);
    inputs.set("mode", Value::Text("B".into()));
    inputs.set("length", Value::Int(3));
    inputs.set("source", Value::Text("open".into()));
    let changed = s.study(&inputs.normalized(m)).run(&b, H1);
    let want = (b[18].open + b[19].open + b[20].open) / 3.0;
    assert!((changed.plots[0][20] - want).abs() < 1e-12);
}

#[test]
fn hline_editable_and_mintick_format() {
    let src = "//@version=6\nindicator(\"H\", format=format.mintick)\nhline(50, editable=false)\nhline(70)\nplot(close, format=format.mintick)";
    let s = compile(src, "h.pine", Env::default()).unwrap();
    let m = s.meta();
    assert_eq!((m.hlines[0].editable, m.hlines[1].editable), (false, true));
    assert!(matches!(m.format, opentern_series::study::Format::Price));
    assert!(matches!(
        m.plots[0].format(opentern_series::study::Format::Fixed(2)),
        opentern_series::study::Format::Price
    ));
}

#[test]
fn plot_colours_map_to_the_palette() {
    let src = "//@version=5\nindicator(\"C\")\nplot(close, color = close > close[1] ? color.green : color.red)\n\
               plot(close, color = color.rgb(bar_index % 256, 0, 0))\nbgcolor(bar_index % 2 == 0 ? color.new(color.blue, 80) : na)";
    let s = compile(src, "c.pine", Env::default()).unwrap();
    assert_eq!(s.meta().plots[0].colors.len(), 2);
    let out = s.study(&Inputs::default()).run(&bars(6), H1);
    // Palette indices for constant colours, raw colours otherwise.
    assert!(out.colors[0].iter().all(|c| *c <= 1));
    assert!(out.raw[0].iter().all(|c| *c == 0));
    assert_eq!(out.raw[1][3], 0x030000FF);
    // bgcolor is a colour plot of its own: shown where its colour isn't na.
    assert_eq!(s.meta().plots[2].style, opentern_series::study::PlotStyle::Background);
    assert!(out.plots[2][0].is_finite());
    assert!(out.plots[2][1].is_nan());
}

/// The token's own line and column, also past a string wrapped onto
/// several lines (v6) and in a statement that isn't its line's first.
#[test]
fn errors_name_the_column() {
    let at = |body: &str| {
        let e = err(body);
        (e.line, e.col)
    };
    assert_eq!(at("plot(close + nope)"), (3, 14));
    assert_eq!(at("a = 1, b = nope"), (3, 12));
    assert_eq!(at("s = \"one\n  two\" + nope\nplot(close)"), (4, 10));
    assert_eq!(at("s = \"\"\"é\ntwo\"\"\" + nope\nplot(close)"), (4, 10));
    assert_eq!(at("plot(ta.sma(close, 5),\n     color = nope)"), (4, 14));
    assert_eq!(at("f(x) =>\n    y = x\n    y + nope\nplot(f(1))"), (5, 9));
    // After an argument that's fine, the call's own place.
    assert_eq!(at("x = 1 + ta.sma(ta.ema(close, 3))\nplot(x)"), (3, 9));
    // While running, the line in the function.
    assert_eq!(err("f(x) =>\n    runtime.error(\"no\")\n    x\nplot(f(1))").line, 4);
}

#[test]
fn errors_name_the_line() {
    let e = err("x = 1\ny = foo + 1");
    assert_eq!(e.line, 4);
    assert!(e.message.contains("foo"), "{}", e.message);
    let e = err("if close > open\n    plot(close)");
    assert!(e.message.contains("local"), "{}", e.message);
    let e = err("x = 1\nruntime.error(\"boom\")");
    assert_eq!((e.line, e.message.as_str()), (4, "boom"));
    let e = err("n = 0\nwhile true\n    n += 1");
    assert!(e.message.contains("loop"), "{}", e.message);
    let e = err("plot(ta.sma(close, 0))");
    assert!(e.message.contains("greater than 0"), "{}", e.message);
    assert!(compile("plot(close)", "x", Env::default()).is_err());
}

#[test]
fn forming_bar_rolls_back() {
    // Through the real runtime: closed bars are stepped once, the last bar
    // on a clone each time it changes.
    let src = "//@version=5\nindicator(\"Count\")\nvar n = 0\nn += 1\nplot(n)\nplot(ta.sma(close, 3))";
    let s = compile(src, "count.pine", Env::default()).unwrap();
    let meta = s.meta();
    let mut inst = Instance::with_factory(meta, &meta.default_inputs(), s.factory());
    let mut b = bars(5);
    let sess = vec![false; 5];
    inst.recompute(&b, &sess, H1);
    assert_eq!(inst.out.plots[0], vec![1.0, 2.0, 3.0, 4.0, 5.0]);
    // Ticks on the forming bar don't add up.
    for k in 0..3 {
        b[4].close += 1.0 + k as f64;
        inst.update(&b, &sess, H1);
        assert_eq!(inst.out.plots[0][4], 5.0);
        let want = (b[2].close + b[3].close + b[4].close) / 3.0;
        assert!((inst.out.plots[1][4] - want).abs() < 1e-12);
    }
    // A new bar commits the old one.
    let mut next = b[4];
    next.time += 3_600_000;
    b.push(next);
    let sess = vec![false; 6];
    inst.update(&b, &sess, H1);
    assert_eq!(inst.out.plots[0], vec![1.0, 2.0, 3.0, 4.0, 5.0, 6.0]);
}

#[test]
fn shapes_and_candles() {
    let src = "//@version=5\nindicator(\"S\", overlay = true)\nplotshape(close > open, style = shape.triangleup, location = location.belowbar)\n\
               plotchar(bar_index == 1, char = \"x\")\nplotcandle(open, high, low, close, color = close > open ? color.green : color.red)";
    let s = compile(src, "s.pine", Env::default()).unwrap();
    let m = s.meta();
    assert_eq!(m.plots.len(), 2 + 4);
    assert_eq!(m.plots[2].style, opentern_series::study::PlotStyle::Candle);
    let b = bars(3);
    let out = s.study(&Inputs::default()).run(&b, H1);
    assert_eq!(out.plots[0][0], 1.0);
    assert_eq!(out.plots[1], [0.0, 1.0, 0.0]);
    assert_eq!(out.plots[5][2], b[2].close);
}

#[test]
fn comma_declarations_and_continuations() {
    let v = plot("a = 1, b = 2\nc = a +\n  b\nplot(c)", 1);
    assert_eq!(v[0], 3.0);
}

/// A Pine strategy and the same logic driven straight at the broker give the
/// same trades.
#[test]
fn strategy_orders_go_to_the_broker() {
    use opentern_engine::{Broker, Order, OrderKind, Props};
    let src = "//@version=5\nstrategy(\"Cross\", overlay = true, initial_capital = 10000, default_qty_type = strategy.percent_of_equity, default_qty_value = 50, commission_type = strategy.commission.percent, commission_value = 0.1)\n\
               f = ta.sma(close, 3)\ns = ta.sma(close, 8)\nif ta.crossover(f, s)\n    strategy.entry(\"L\", strategy.long)\n\
               if ta.crossunder(f, s)\n    strategy.entry(\"S\", strategy.short)\nplot(strategy.position_size)";
    let s = compile(src, "x.pine", Env::default()).unwrap();
    assert_eq!(s.kind(), crate::Kind::Strategy);
    let b = bars(300);
    let mut st = s.study(&Inputs::default());
    let out = st.run(&b, H1);
    assert!(st.error().is_none(), "{:?}", st.error());
    let pine = st.broker().unwrap().clone();
    assert!(pine.trades.len() > 5, "{} trades", pine.trades.len());
    // The same by hand.
    let props = Props::from_json(s.strategy_props().unwrap(), 0.01, 0.0);
    assert_eq!(props.initial_capital, 10000.0);
    assert_eq!(props.qty_type, opentern_engine::QtyType::PercentOfEquity);
    let mut br = Broker::new(props);
    let (mut f, mut sl) = (opentern_series::ta::Sma::new(3), opentern_series::ta::Sma::new(8));
    let mut cross = opentern_series::ta::Cross::default();
    for (i, x) in b.iter().enumerate() {
        br.open_bar(i, x);
        let (over, under) = cross.update(f.update(x.close), sl.update(x.close));
        if over {
            let mut o = Order::market("L", OrderKind::Entry, true);
            o.comment = "L".into();
            br.submit(o);
        }
        if under {
            let mut o = Order::market("S", OrderKind::Entry, false);
            o.comment = "S".into();
            br.submit(o);
        }
        br.close_bar(x);
    }
    assert_eq!(pine.trades, br.trades);
    assert_eq!(pine.equity, br.equity);
    // strategy.position_size is read on each bar's close.
    assert_eq!(out.plots[0], br.position);
}

/// `behind_chart` (true unless set false) and `explicit_plot_zorder`
/// (the script's order of plots, fills and hlines) reach the chart.
#[test]
fn draw_order_follows_the_declaration() {
    use crate::{DrawOrder, Layer};
    let order = |decl: &str| {
        let src = format!(
            "//@version=6\n{decl}\nh = hline(1)\na = plot(close)\nb = plot(open)\nfill(a, b)\ng = hline(2)\nfill(h, g)"
        );
        let s = compile(&src, "z.pine", Env::default()).unwrap();
        let meta = s.meta();
        let mut inst = Instance::with_factory(meta, &meta.default_inputs(), s.factory());
        inst.recompute(&bars(3), &[false; 3], H1);
        inst.latest_state()
            .and_then(|a| a.downcast_ref::<crate::PineStudy>())
            .map(|p| p.draw_order().clone())
            .expect("pine")
    };
    assert_eq!(order("indicator(\"Z\")"), DrawOrder::default());
    assert!(order("indicator(\"Z\", behind_chart = true)").behind);
    assert!(!order("indicator(\"Z\", behind_chart = false)").behind);
    assert_eq!(
        order("indicator(\"Z\", explicit_plot_zorder = true)").layers,
        Some(vec![
            Layer::HLine(0),
            Layer::Plot(0),
            Layer::Plot(1),
            Layer::Fill(0),
            Layer::HLine(1),
            Layer::Fill(1),
        ])
    );
}

/// `fill_orders_on_standard_ohlc` on a Heikin Ashi chart: the strategy
/// runs on the chart's bars but fills at the bars as they traded; without
/// it, at the chart's (issue #51).
#[test]
fn standard_ohlc_fills_on_the_traded_bars() {
    let script = |flag: bool| {
        format!(
            "//@version=6\nstrategy(\"HA\", fill_orders_on_standard_ohlc = {flag})\nif bar_index == 2\n    strategy.entry(\"L\", strategy.long)\nplot(close)"
        )
    };
    let real = bars(6);
    // The chart's bars: the same times, other prices (as Heikin Ashi's).
    let shown: Vec<Bar> = real
        .iter()
        .map(|b| Bar {
            open: b.open + 50.0,
            high: b.high + 50.0,
            low: b.low + 50.0,
            close: b.close + 50.0,
            ..*b
        })
        .collect();
    let sess = vec![false; real.len()];
    let entry = |flag: bool| {
        let s = compile(&script(flag), "ha.pine", Env::default()).unwrap();
        let meta = s.meta();
        let mut inst = Instance::with_factory(meta, &meta.default_inputs(), s.factory());
        inst.set_real(Some(std::sync::Arc::new(real.clone())));
        inst.recompute(&shown, &sess, H1);
        let st = inst
            .latest_state()
            .and_then(|a| a.downcast_ref::<crate::PineStudy>())
            .expect("pine");
        // The long is still open at the end: its lot has the entry price.
        st.broker()
            .expect("broker")
            .lots
            .first()
            .map(|l| l.price)
            .expect("an entry")
    };
    assert_eq!(entry(true), real[3].open, "fills at the traded open");
    assert_eq!(entry(false), shown[3].open, "fills at the chart's open");
}

/// `chart.is_*` say what the chart is, whatever interval is asked for.
#[test]
fn scripts_know_the_chart_type() {
    use opentern_series::study::{About, ChartKind};
    let names = ["standard", "heikinashi", "renko", "linebreak", "kagi", "pnf", "range"];
    let mut src = String::from("//@version=6\nindicator(\"K\")\n");
    for n in names {
        src += &format!("plot(chart.is_{n} ? 1 : 0)\n");
    }
    src += "plot(request.security(syminfo.tickerid, \"240\", chart.is_renko ? 1 : 0))\n";
    let b = bars(12);
    let env = Env::default();
    // (Longer bars of a chart of bricks are the symbol's own.)
    let four: Vec<Bar> = b.chunks(4).map(|c| c[0]).collect();
    let key = crate::feed_key(&env.tickerid, Timeframe::new(4, Unit::Hour));
    env.feeds.write().unwrap().insert(key, std::sync::Arc::new(four));
    let s = compile(&src, "k.pine", env).unwrap();
    let meta = s.meta();
    let kinds = [
        ChartKind::Standard,
        ChartKind::HeikinAshi,
        ChartKind::Renko,
        ChartKind::LineBreak,
        ChartKind::Kagi,
        ChartKind::PointFigure,
    ];
    for (k, kind) in kinds.into_iter().enumerate() {
        let mut inst = Instance::with_factory(meta, &meta.default_inputs(), s.factory());
        inst.set_about(About {
            kind,
            ..Default::default()
        });
        inst.recompute(&b, &vec![false; b.len()], H1);
        let last: Vec<f64> = inst.out.plots.iter().map(|p| *p.last().unwrap()).collect();
        for (j, n) in names.iter().enumerate() {
            assert_eq!(last[j], f64::from(j == k), "{kind:?}: chart.is_{n}");
        }
        assert_eq!(last[names.len()], f64::from(kind == ChartKind::Renko), "{kind:?}");
    }
}

#[test]
fn strategy_exits_and_variables() {
    let src = "//@version=5\nstrategy(\"Bracket\", process_orders_on_close = false)\n\
               if bar_index == 2\n    strategy.entry(\"L\", strategy.long, qty = 2)\n\
               strategy.exit(\"X\", \"L\", profit = 400, loss = 400)\n\
               plot(strategy.closedtrades)\nplot(strategy.opentrades)\nplot(strategy.closedtrades > 0 ? strategy.closedtrades.exit_bar_index(0) : na)";
    let s = compile(src, "b.pine", Env::default()).unwrap();
    let b = bars(60);
    let mut st = s.study(&Inputs::default());
    let out = st.run(&b, H1);
    assert!(st.error().is_none(), "{:?}", st.error());
    let br = st.broker().unwrap();
    assert_eq!(br.trades.len(), 1);
    let t = &br.trades[0];
    assert_eq!(t.entry_bar, 3);
    assert_eq!(t.qty, 2.0);
    // Exited at least 4 away from the entry price (400 ticks of 0.01;
    // more when the bar gapped through the level and filled at its open).
    let moved = (t.exit_price - t.entry_price).abs();
    let at_open = t.exit_price == b[t.exit_bar].open;
    assert!((moved - 4.0).abs() < 1e-9 || (at_open && moved > 4.0), "{t:?}");
    assert!(t.exit_bar > 3);
    assert_eq!(out.plots[1][3], 1.0);
    assert_eq!(out.plots[0][t.exit_bar], 1.0);
    assert_eq!(out.plots[2][t.exit_bar], t.exit_bar as f64);
    // strategy.* in an indicator is an error, with the line.
    let e = err("strategy.entry(\"L\", strategy.long)");
    assert!(e.message.contains("strategy("), "{}", e.message);
}

/// `risk_free_rate` is a % a year, 2 when it isn't given.
#[test]
fn strategies_carry_their_risk_free_rate() {
    for (arg, want) in [
        ("", 2.0),
        (", risk_free_rate = 0", 0.0),
        (", risk_free_rate = 4.5", 4.5),
    ] {
        let src = format!("//@version=6\nstrategy(\"RF\"{arg})\nplot(close)");
        let mut st = compile(&src, "rf.pine", Env::default())
            .unwrap()
            .study(&Inputs::default());
        st.run(&bars(10), H1);
        assert_eq!(st.broker().unwrap().props.risk_free_rate, want, "{arg}");
    }
}

/// Runs `body` and returns what it drew at the end.
fn drawn(head: &str, body: &str, n: usize) -> opentern_series::drawings::Drawings {
    let src = format!("//@version=6\n{head}\n{body}");
    let s = compile(&src, "t.pine", Env::default()).unwrap_or_else(|e| panic!("{e}\n{src}"));
    let mut st = s.study(&Inputs::default());
    st.run(&bars(n), H1);
    if let Some(e) = st.error() {
        panic!("runtime: {e}");
    }
    st.drawings()
}

#[test]
fn arrays() {
    let src = "var a = array.new<float>()\narray.push(a, close)\nif array.size(a) > 3\n    array.shift(a)\nplot(array.size(a))\nplot(array.avg(a))\nplot(a.get(0))";
    let p = run(src, 6);
    assert_eq!(p[0], vec![1.0, 2.0, 3.0, 3.0, 3.0, 3.0]);
    let c: Vec<f64> = bars(6).iter().map(|b| b.close).collect();
    assert!((p[1][5] - (c[3] + c[4] + c[5]) / 3.0).abs() < 1e-9);
    assert_eq!(p[2][5], c[3]);
    // Literals, sort, slices, includes, for-in.
    let p = plot(
        "a = array.from(3, 1, 2)\narray.sort(a)\ns = 0\nfor [i, x] in a\n    s += i * x\nplot(s + (array.includes(a, 2) ? 100 : 0))",
        1,
    );
    assert_eq!(p, vec![0.0 * 1.0 + 1.0 * 2.0 + 2.0 * 3.0 + 100.0]);
    assert!(
        err("a = array.new<int>(2)\nplot(array.get(a, 5))")
            .message
            .contains("out of bounds")
    );
}

#[test]
fn maps_and_matrices() {
    let p = plot(
        "var m = map.new<string, int>()\nm.put(\"k\", nz(m.get(\"k\")) + 1)\nplot(m.get(\"k\") + m.size() * 10)",
        3,
    );
    assert_eq!(p, vec![11.0, 12.0, 13.0]);
    let p = plot(
        "m = matrix.new<float>(2, 2, 1)\nm.set(0, 1, 5)\nt = m.transpose()\nplot(t.get(1, 0) + m.rows() * 100)",
        1,
    );
    assert_eq!(p, vec![205.0]);
    // No way around the 100,000-item cap (issue #59): asking for 10
    // billion would end the app, not just the script.
    for src in [
        "m = matrix.new_float(100000, 100000, 0.0)\nplot(m.rows())",
        "a = matrix.new<float>(100000, 1, 1)\nb = matrix.new<float>(1, 100000, 1)\nplot(matrix.mult(a, b).rows())",
    ] {
        assert!(err(src).message.contains("100,000"), "{src}");
    }
    // A wide matrix's pseudo-inverse is worked out on its small side.
    let p = plot("m = matrix.new<float>(1, 100000, 1)\nplot(matrix.pinv(m).rows())", 1);
    assert_eq!(p, vec![100000.0]);
    // A wide matrix's pseudo-inverse goes through its transpose: [1 2]⁺ = [1 2]ᵀ / 5.
    let p = plot(
        "m = matrix.new<float>(1, 2, 1)\nm.set(0, 1, 2)\np = matrix.pinv(m)\nplot(p.rows() * 100 + p.columns() * 10 + p.get(1, 0) * 5)",
        1,
    );
    assert!((p[0] - 212.0).abs() < 1e-9, "{p:?}");
}

#[test]
fn types_and_methods() {
    let src = "type Acc\n    float sum = 0\n    int n = 0\nmethod add(Acc self, float x) =>\n    self.sum += x\n    self.n += 1\n    self\nmethod mean(Acc self) => self.sum / self.n\nvar acc = Acc.new()\nacc.add(1)\nplot(acc.mean())\nplot(acc.n)";
    let p = run(src, 3);
    assert_eq!(p[0], vec![1.0, 1.0, 1.0]);
    assert_eq!(p[1], vec![1.0, 2.0, 3.0]);
    // Objects are references; copy() makes a new one.
    let p = plot(
        "type P\n    float x\na = P.new(1)\nb = a\nb.x := 2\nc = a.copy()\nc.x := 3\nplot(a.x * 10 + c.x)",
        1,
    );
    assert_eq!(p, vec![23.0]);
    assert!(
        err("type P\n    float x\np = P.new(1)\nplot(p.y)")
            .message
            .contains("y")
    );
}

#[test]
fn drawings_live_until_deleted_or_pushed_out() {
    // One label per bar, capped by max_labels_count, oldest dropped.
    let d = drawn(
        "indicator(\"T\", overlay = true, max_labels_count = 3)",
        "label.new(bar_index, high, str.tostring(bar_index), style = label.style_label_up)",
        10,
    );
    assert_eq!(d.labels.len(), 3);
    assert_eq!(d.labels.iter().map(|l| l.x).collect::<Vec<_>>(), vec![7, 8, 9]);
    assert_eq!((&*d.labels[2].text, &*d.labels[2].style), ("9", "label_up"));
    // A `var` line moved every bar; a deleted label is gone.
    let d = drawn(
        "indicator(\"T\", overlay = true)",
        "var l = line.new(0, close, 0, close, color = color.red, width = 2)\nl.set_xy2(bar_index, close)\nx = label.new(bar_index, close)\nlabel.delete(x)\nplot(l.get_price(0))",
        5,
    );
    assert!(d.labels.is_empty());
    assert_eq!(d.lines.len(), 1);
    assert_eq!((d.lines[0].x1, d.lines[0].x2, d.lines[0].width), (0, 4, 2.0));
    // v6's red.
    assert_eq!(d.lines[0].color, 0xF236_45FF);
}

#[test]
fn points_boxes_tables_and_polylines() {
    let d = drawn(
        "indicator(\"T\", overlay = true)",
        "if barstate.islast\n    p1 = chart.point.from_index(bar_index - 2, low)\n    p2 = chart.point.now(high)\n    box.new(p1, p2, border_color = color.green)\n    line.new(p1, p2)\n    polyline.new(array.from(p1, p2, chart.point.from_index(bar_index, low)), closed = true)\n    t = table.new(position.top_right, 2, 2)\n    t.cell(1, 1, \"hi\", text_color = color.white)",
        5,
    );
    assert_eq!((d.boxes[0].left, d.boxes[0].right), (2, 4));
    assert_eq!((d.lines[0].x1, d.lines[0].x2), (2, 4));
    assert_eq!(d.polylines[0].points.len(), 3);
    assert!(d.polylines[0].closed);
    let t = &d.tables[0];
    assert_eq!((&*t.position, t.columns, t.rows), ("top_right", 2, 2));
    assert_eq!(&*t.cells[3].text, "hi");
    assert!(
        err("t = table.new(position.top_right, 1, 1)\nt.cell(3, 0, \"x\")")
            .message
            .contains("outside")
    );
}

/// A point standing in for the coordinates, then positional and named
/// arguments mixed: the named ones keep their slots. They used to slide into
/// the coordinates' slots, so a dashed line came out solid and a label lost
/// its text colour (Smart Money Concepts draws exactly this way).
#[test]
fn a_point_keeps_the_named_arguments_after_a_positional_one() {
    let d = drawn(
        "indicator(\"T\", overlay = true)",
        "if barstate.islast\n    p1 = chart.point.from_index(bar_index - 2, low)\n    p2 = chart.point.now(high)\n    line.new(p1, p2, xloc.bar_index, color = color.red, style = line.style_dashed, width = 3)\n    label.new(p1, \"BOS\", xloc.bar_index, color = color(na), textcolor = color.teal, style = label.style_label_up, size = size.tiny)",
        5,
    );
    let l = &d.lines[0];
    assert_eq!((&*l.style, l.width), ("dashed", 3.0));
    assert_eq!(l.color, 0xF236_45FF);
    let b = &d.labels[0];
    assert_eq!((&*b.text, &*b.style, &*b.size), ("BOS", "label_up", "tiny"));
    assert_eq!(b.color, 0, "color(na) is no bubble");
    assert_eq!(b.textcolor, 0x0899_81FF);
}

/// A parameter given twice is a mistake, not a value to guess between:
/// TradingView says so, and the point overload's arguments move by what was
/// left out, so a silent overwrite lands the wrong values in the wrong slots.
#[test]
fn a_parameter_given_twice_is_an_error() {
    let e = err("label.new(bar_index, high, \"a\", text = \"b\")");
    assert!(
        e.message.contains("text") && e.message.contains("twice"),
        "{}",
        e.message
    );
    let e = err("plot(close, \"p\", 1, color = color.red, 2)");
    assert!(e.message.contains("twice"), "{}", e.message);
}

/// The `chart.point` versions by their own parameter names, and mixed with
/// the rest given by position or by name.
#[test]
fn drawings_take_points_by_name() {
    let d = drawn(
        "indicator(\"T\", overlay = true)",
        "if barstate.islast\n    p1 = chart.point.from_index(bar_index - 2, high)\n    p2 = chart.point.from_index(bar_index, low)\n    label.new(point = p1, text = \"A\", style = label.style_label_up)\n    line.new(first_point = p1, second_point = p2, style = line.style_dotted, width = 2)\n    box.new(top_left = p1, bottom_right = p2, bgcolor = color.teal)\n    box.new(p1, p2, color.red, 2, line.style_dashed, bgcolor = color(na), text = \"Z\")",
        5,
    );
    let l = &d.labels[0];
    assert_eq!((l.x, &*l.text, &*l.style), (2, "A", "label_up"));
    let ln = &d.lines[0];
    assert_eq!((ln.x1, ln.x2, &*ln.style, ln.width), (2, 4, "dotted", 2.0));
    assert!(ln.y1 > ln.y2, "high to low");
    let b = &d.boxes[0];
    assert_eq!(
        (b.left, b.right, b.bgcolor, b.border_color),
        (2, 4, 0x0899_81FF, 0x2196_F3FF)
    );
    let b = &d.boxes[1];
    assert_eq!(
        (b.border_color, b.border_width, &*b.border_style),
        (0xF236_45FF, 2.0, "dashed")
    );
    assert_eq!((b.bgcolor, &*b.text), (0, "Z"));
}

/// Issue #124's script, and the options drawings had that were dropped:
/// `force_overlay`, `text_wrap` and bold text.
#[test]
fn drawings_keep_their_overlay_wrap_and_bold() {
    let d = drawn(
        "indicator(\"T\")",
        "if barstate.islast\n    line.new(time, low, time + 1, low, xloc.bar_time, extend.right, color.red, line.style_dashed)\n    line.new(bar_index - 1, low, bar_index, high, force_overlay = true)\n    label.new(bar_index, high, \"A\", force_overlay = true, text_formatting = text.format_bold + text.format_italic)\n    b = box.new(bar_index - 2, high, bar_index, low, text = \"long text\", text_wrap = text.wrap_auto, force_overlay = true)\n    box.new(bar_index - 2, high, bar_index, low, text = \"t\")\n    t = table.new(position.top_right, 1, 1, force_overlay = true)\n    table.cell(t, 0, 0, \"x\", text_formatting = text.format_bold)\n    polyline.new(array.from(chart.point.now(high), chart.point.now(low)), force_overlay = true)",
        5,
    );
    let l = &d.lines[0];
    assert_eq!(
        (l.x2 - l.x1, &*l.extend, &*l.style, l.overlay),
        (1, "right", "dashed", false)
    );
    assert!(d.lines[1].overlay);
    assert!(d.labels[0].overlay && d.labels[0].bold);
    assert!(d.boxes[0].overlay && d.boxes[0].wrap);
    assert!(!d.boxes[1].overlay && !d.boxes[1].wrap && !d.boxes[1].bold);
    assert!(d.tables[0].overlay && d.tables[0].cells[0].bold);
    assert!(d.polylines[0].overlay);
    let d = drawn(
        "indicator(\"T\")",
        "var b = box.new(0, 1, 1, 0, text = \"t\")\nvar l = label.new(0, 1)\nif barstate.islast\n    box.set_text_wrap(b, text.wrap_auto)\n    box.set_text_formatting(b, text.format_bold)\n    label.set_text_formatting(l, text.format_bold)",
        3,
    );
    assert!(d.boxes[0].wrap && d.boxes[0].bold && d.labels[0].bold);
}

/// A point the compiler can't see (it comes from a function): the drawing
/// still tells the positional arguments from the named ones.
#[test]
fn a_point_from_a_function_keeps_the_named_arguments() {
    let d = drawn(
        "indicator(\"T\", overlay = true)\nat(i) => chart.point.from_index(i, high)",
        "if barstate.islast\n    label.new(at(bar_index - 1), \"BOS\", xloc.bar_index, color = color(na), textcolor = color.teal, size = size.tiny)\n    line.new(at(bar_index - 3), at(bar_index), xloc.bar_index, style = line.style_dashed, width = 3)",
        5,
    );
    let l = &d.labels[0];
    assert_eq!(
        (l.x, &*l.text, &*l.size, l.color, l.textcolor),
        (3, "BOS", "tiny", 0, 0x0899_81FF)
    );
    let ln = &d.lines[0];
    assert_eq!((ln.x1, ln.x2, &*ln.style, ln.width), (1, 4, "dashed", 3.0));
}

/// A point fills its coordinates: giving one beside it, or giving a later
/// parameter both by position and by name, is a mistake whether the compiler
/// sees the point or the drawing only meets it when the script runs.
#[test]
fn a_point_call_with_an_argument_twice_is_an_error() {
    let known = "p = chart.point.from_index(bar_index, high)\n";
    let unknown = "at(i) => chart.point.from_index(i, high)\np = at(bar_index)\n";
    for head in [known, unknown] {
        let e = err(&format!("{head}label.new(p, \"A\", text = \"B\")"));
        assert!(e.message.contains("\"text\" twice"), "{}", e.message);
        let e = err(&format!("{head}line.new(p, p, xloc.bar_index, xloc = xloc.bar_time)"));
        assert!(e.message.contains("\"xloc\" twice"), "{}", e.message);
        let e = err(&format!("{head}label.new(p, y = 1)"));
        assert!(e.message.contains("\"y\""), "{}", e.message);
    }
    let e = err("p = chart.point.now()\nlabel.new(point = p, x = 1)");
    assert!(e.message.contains("\"x\""), "{}", e.message);
}

/// The binding rules hold for methods too, whose parameters are known only
/// when the receiver picks one at run time.
#[test]
fn a_method_with_an_argument_twice_is_an_error() {
    let e = err(
        "type P\n    float v\nmethod scale(P this, float k, float add = 0) => this.v * k + add\np = P.new(1)\nx = p.scale(2, k = 3)",
    );
    assert!(e.message.contains("\"k\" twice"), "{}", e.message);
    let e = err("type P\n    float v\nmethod scale(P this, float k) => this.v * k\np = P.new(1)\nx = p.scale(2, 3)");
    assert!(e.message.contains("Too many arguments"), "{}", e.message);
}

/// A colour left out is Pine's default; an explicit or computed `na` is
/// none (`box.new(border_color = na)` has no border), in every form.
#[test]
fn na_colours_mean_none_left_out_ones_the_default() {
    let d = drawn(
        "indicator(\"T\", overlay = true)",
        "if barstate.islast\n    box.new(bar_index - 3, high, bar_index, low)\n    box.new(bar_index - 3, high, bar_index, low, border_color = na, bgcolor = color.red)\n    box.new(bar_index - 3, high, bar_index, low, na)\n    p1 = chart.point.from_index(bar_index - 2, low)\n    p2 = chart.point.now(high)\n    box.new(p1, p2)\n    box.new(p1, p2, na)\n    c = close > 1e9 ? color.red : na\n    label.new(bar_index, high, \"a\")\n    label.new(bar_index, high, \"b\", color = c)\n    line.new(bar_index - 1, low, bar_index, high)\n    line.new(bar_index - 1, low, bar_index, high, color = c)\n    t = table.new(position.top_right, 1, 2)\n    t.cell(0, 0, \"x\")\n    t.cell(0, 1, \"y\", text_color = na)",
        5,
    );
    const BLUE: u32 = 0x2196_F3FF;
    let b = &d.boxes;
    assert_eq!((b[0].border_color, b[0].bgcolor), (BLUE, BLUE), "left out: blue");
    assert_eq!(b[1].border_color, 0, "border_color = na: none");
    assert_eq!(b[2].border_color, 0, "positional na");
    assert_eq!(b[3].border_color, BLUE, "points, left out");
    assert_eq!(b[4].border_color, 0, "points, positional na");
    assert_eq!(d.labels[0].color, BLUE);
    assert_eq!(d.labels[1].color, 0, "a computed na");
    assert_eq!((d.lines[0].color, d.lines[1].color), (BLUE, 0));
    let t = &d.tables[0];
    assert_ne!(t.cells[0].text_color, 0, "the method form, left out: the default");
    assert_eq!(t.cells[1].text_color, 0);
}

/// Daily closes of the hourly test bars (UTC days), and for each hourly
/// bar the index of its day.
fn days(n: usize) -> (Vec<f64>, Vec<usize>) {
    let mut closes = Vec::new();
    let mut day_of = Vec::new();
    let mut cur = i64::MIN;
    for b in bars(n) {
        let d = b.time.div_euclid(86_400_000);
        if d != cur {
            cur = d;
            closes.push(b.close);
        }
        *closes.last_mut().unwrap() = b.close;
        day_of.push(closes.len() - 1);
    }
    (closes, day_of)
}

#[test]
fn security_on_a_higher_timeframe() {
    let n = 24 * 6;
    let (closes, day_of) = days(n);
    let b = bars(n);
    // The bars start at 12:26 on the first day: that day is cut off, so
    // it's left out (built from its last hours, its open, high, low and
    // volume would be wrong).
    // lookahead off: the last finished day, or this day on its last bar.
    let expected = |i: usize| -> f64 {
        let d = day_of[i];
        let last_of_day = i + 1 < n && day_of[i + 1] != d;
        if d == 0 {
            f64::NAN
        } else if last_of_day {
            closes[d]
        } else if d == 1 {
            f64::NAN
        } else {
            closes[d - 1]
        }
    };
    let p = plot("plot(request.security(syminfo.tickerid, \"D\", close))", n);
    for (i, &a) in p.iter().enumerate() {
        let e = expected(i);
        assert!(a == e || (a.is_nan() && e.is_nan()), "bar {i}: {a} vs {e}");
    }
    // ta.* inside steps once per day; a variable is recomputed on the day.
    let sma3 = |d: usize| (closes[d] + closes[d - 1] + closes[d - 2]) / 3.0;
    for src in [
        "plot(request.security(syminfo.tickerid, \"1D\", ta.sma(close, 3)))",
        "ma = ta.sma(close, 3)\nplot(request.security(syminfo.tickerid, \"D\", ma))",
        "f() => ta.sma(close, 3)\nplot(request.security(syminfo.tickerid, \"D\", f()))",
    ] {
        let p = plot(src, n);
        let last_full = day_of[n - 1] - 1;
        assert!((p[n - 2] - sma3(last_full)).abs() < 1e-9, "{src}");
    }
    // The non-repainting idiom: yesterday's close from the day's first bar.
    let p = plot(
        "plot(request.security(syminfo.tickerid, \"D\", close[1], lookahead = barmerge.lookahead_on))",
        n,
    );
    for i in 0..n {
        let d = day_of[i];
        if d > 1 {
            assert_eq!(p[i], closes[d - 1], "bar {i}");
        }
    }
    // gaps_on: a value only where a day finishes.
    let p = plot(
        "plot(request.security(syminfo.tickerid, \"D\", close, gaps = barmerge.gaps_on))",
        n,
    );
    let shown = p.iter().filter(|v| !v.is_nan()).count();
    // The first day is cut off and the last is still open.
    assert_eq!(shown, closes.len() - 2);
    assert!(b.len() == n);
    // Same timeframe is just the expression.
    assert_eq!(
        plot("plot(request.security(syminfo.tickerid, \"60\", close))", 3),
        b[..3].iter().map(|b| b.close).collect::<Vec<_>>()
    );
}

/// Daily bars of a coin (UTC days) from `first` for `n` days.
fn daily(first: jiff::civil::Date, n: usize) -> Vec<Bar> {
    let start = jiff::civil::date(1970, 1, 1).until(first).unwrap().get_days() as i64;
    (0..n)
        .map(|i| {
            let x = i as f64;
            let c = 100.0 + (x * 0.37).sin() * 9.0 + x * 0.05;
            Bar {
                time: (start + i as i64) * 86_400_000,
                open: c - 0.4,
                high: c + 1.0 + (x * 1.3).cos().abs() * 4.0,
                low: c - 1.0 - (x * 0.9).sin().abs() * 4.0,
                close: c,
                quote_volume: None,
                volume: 1000.0 + x,
            }
        })
        .collect()
}

/// Runs `src` on daily crypto bars; `whole` says the bars start at the
/// coin's first.
fn run_daily(src: &str, bars: &[Bar], whole: bool) -> Vec<f64> {
    let env = Env {
        tickerid: "BINANCE:BTCUSDT".into(),
        kind: "crypto".into(),
        timezone: "UTC".into(),
        ..Env::default()
    };
    let s = compile(src, "t.pine", env).unwrap_or_else(|e| panic!("{e}\n{src}"));
    let meta = s.meta();
    let mut inst = Instance::with_factory(meta, &meta.default_inputs(), s.factory());
    inst.set_whole_history(whole);
    inst.recompute(bars, &vec![true; bars.len()], Timeframe::new(1, Unit::Day));
    inst.out.plots.remove(0)
}

/// The months of `bars` as summed by hand: (first day's index, last
/// day's index, open, high, low, close, volume).
fn months_of(bars: &[Bar]) -> Vec<(usize, usize, [f64; 5])> {
    let mut out: Vec<(usize, usize, [f64; 5])> = Vec::new();
    let mut cur = None;
    for (i, b) in bars.iter().enumerate() {
        let d = jiff::Timestamp::from_millisecond(b.time)
            .unwrap()
            .to_zoned(jiff::tz::TimeZone::UTC)
            .date();
        let m = (d.year(), d.month());
        if cur == Some(m) {
            let o = out.last_mut().unwrap();
            o.1 = i;
            o.2[1] = o.2[1].max(b.high);
            o.2[2] = o.2[2].min(b.low);
            o.2[3] = b.close;
            o.2[4] += b.volume;
        } else {
            out.push((i, i, [b.open, b.high, b.low, b.close, b.volume]));
            cur = Some(m);
        }
    }
    out
}

/// A month built from a chart that starts on the 17th would hold only its
/// last days (a wrong open, high, low and volume): `request.security` and
/// `indicator(timeframe)` leave it out, and every later month is exact.
/// From the 1st, or when the chart starts at the coin's listing, the
/// first month counts.
#[test]
fn a_cut_off_first_month_is_left_out() {
    let fields = "[open, high, low, close, volume]";
    let secured = |f: &str| {
        format!(
            "//@version=6\nindicator(\"T\")\n[o, h, l, c, v] = request.security(syminfo.tickerid, \"1M\", {fields})\nplot({f})"
        )
    };
    for (first, cut) in [
        (jiff::civil::date(2024, 1, 17), true),
        (jiff::civil::date(2024, 2, 1), false),
    ] {
        let bars = daily(first, 200);
        let months = months_of(&bars);
        for (k, f) in ["o", "h", "l", "c", "v"].into_iter().enumerate() {
            for whole in [false, true] {
                let p = run_daily(&secured(f), &bars, whole);
                for (m, &(a, z, vals)) in months.iter().enumerate() {
                    let skipped = cut && !whole && m == 0;
                    // Lookahead off: a month shows from its last day on.
                    let at_end = p[z];
                    if skipped {
                        assert!(
                            p[a..=z].iter().all(|v| v.is_nan()),
                            "{first} {f}: the cut-off month shows"
                        );
                    } else if z + 1 < bars.len() {
                        assert!(
                            (at_end - vals[k]).abs() < 1e-9,
                            "{first} {f} month {m}: {at_end} vs {}",
                            vals[k]
                        );
                    }
                }
            }
        }
        // A script on a timeframe of its own: the same.
        let own = "//@version=6\nindicator(\"T\", timeframe = \"1M\")\nplot(high)";
        let p = run_daily(own, &bars, false);
        let (a, z, vals) = months[0];
        if cut {
            assert!(
                p[a..=z].iter().all(|v| v.is_nan()),
                "{first}: own timeframe shows the cut-off month"
            );
        } else {
            assert!(
                (p[z] - vals[1]).abs() < 1e-9,
                "{first}: own timeframe {} vs {}",
                p[z],
                vals[1]
            );
        }
        let (_, z, vals) = months[1];
        assert!(
            (p[z] - vals[1]).abs() < 1e-9,
            "{first}: second month {} vs {}",
            p[z],
            vals[1]
        );
    }
}

#[test]
fn security_still_refuses_what_it_cant_recompute() {
    let e = err("for i = 0 to 2\n    request.security(syminfo.tickerid, \"D\", close[i])\nplot(close)");
    assert!(e.message.contains("function"), "{}", e.message);
}

/// Runs `body` with `feeds` loaded; returns the first plot and what the
/// script asked for.
fn run_fed(body: &str, b: &[Bar], env: Env) -> (Vec<f64>, Vec<(String, Timeframe)>) {
    let src = format!("//@version=6\nindicator(\"T\")\n{body}");
    let s = compile(&src, "t.pine", env).unwrap_or_else(|e| panic!("{e}\n{src}"));
    let mut st = s.study(&Inputs::default());
    let out = st.run(b, H1);
    if let Some(e) = st.error() {
        panic!("runtime: {e}");
    }
    (
        out.plots[0].clone(),
        st.wanted().iter().map(|w| (w.symbol.clone(), w.tf)).collect(),
    )
}

#[test]
fn security_on_other_symbols_and_lower_timeframes() {
    let n = 48;
    let b = bars(n);
    let env = Env::default();
    // Not loaded yet: na, and the script says what it needs.
    let (p, wanted) = run_fed(
        "plot(request.security(\"BINANCE:ETHUSDT\", \"60\", close))",
        &b,
        env.clone(),
    );
    assert!(p.iter().all(|v| v.is_nan()));
    assert_eq!(wanted, vec![("BINANCE:ETHUSDT".to_string(), H1)]);
    // Another symbol on the same timeframe: its bar at the same time.
    let other: Vec<Bar> = b
        .iter()
        .map(|x| Bar {
            close: x.close * 2.0,
            ..*x
        })
        .collect();
    env.feeds.write().unwrap().insert(
        crate::feed_key("BINANCE:ETHUSDT", H1),
        std::sync::Arc::new(other.clone()),
    );
    let (p, wanted) = run_fed(
        "plot(request.security(\"BINANCE:ETHUSDT\", \"60\", close))",
        &b,
        env.clone(),
    );
    assert!(wanted.is_empty());
    for i in 0..n {
        assert_eq!(p[i], other[i].close, "bar {i}");
    }
    // ta.* inside runs on the other series.
    let (p, _) = run_fed(
        "plot(request.security(\"BINANCE:ETHUSDT\", \"60\", ta.sma(close, 3)))",
        &b,
        env.clone(),
    );
    assert!((p[10] - (other[8].close + other[9].close + other[10].close) / 3.0).abs() < 1e-9);
    // A lower timeframe of this chart's symbol: two 30-minute bars an hour.
    let m30 = Timeframe::new(30, Unit::Minute);
    let halves: Vec<Bar> = b
        .iter()
        .flat_map(|x| {
            let mid = (x.open + x.close) / 2.0;
            [
                Bar {
                    time: x.time,
                    close: mid,
                    ..*x
                },
                Bar {
                    time: x.time + 1_800_000,
                    open: mid,
                    ..*x
                },
            ]
        })
        .collect();
    env.feeds
        .write()
        .unwrap()
        .insert(crate::feed_key(&env.tickerid, m30), std::sync::Arc::new(halves.clone()));
    let (p, _) = run_fed(
        "plot(request.security(syminfo.tickerid, \"30\", close))",
        &b,
        env.clone(),
    );
    for i in 0..n {
        assert_eq!(p[i], b[i].close, "the last half hour's close, bar {i}");
    }
    let (p, _) = run_fed(
        "v = request.security_lower_tf(syminfo.tickerid, \"30\", close)\nplot(array.size(v))\nplot(array.get(v, 0))",
        &b,
        env.clone(),
    );
    assert!(p.iter().all(|v| *v == 2.0));
    let src = "//@version=6\nindicator(\"T\")\nv = request.security_lower_tf(syminfo.tickerid, \"30\", close)\nplot(array.get(v, 0))";
    let s = compile(src, "t.pine", env.clone()).unwrap();
    let out = s.study(&Inputs::default()).run(&b, H1);
    assert_eq!(out.plots[0][5], halves[10].close);
    // An input picks the symbol.
    let (p, _) = run_fed(
        "s = input.symbol(\"BINANCE:ETHUSDT\", \"Symbol\")\nplot(request.security(s, \"60\", close))",
        &b,
        env,
    );
    assert_eq!(p[3], other[3].close);
}

#[test]
fn a_stocks_day_ends_at_the_close() {
    // NASDAQ, 1h bars 09:30–15:30 New York (UTC−4 in October): 7 a day.
    let env = Env {
        tickerid: "NASDAQ:AAPL".into(),
        kind: "stock".into(),
        timezone: "America/New_York".into(),
        ..Env::default()
    };
    let monday = "2026-10-12T13:30:00Z"
        .parse::<jiff::Timestamp>()
        .unwrap()
        .as_millisecond();
    let mut b = Vec::new();
    for day in 0..3 {
        for h in 0..7 {
            let c = 100.0 + (day * 10 + h) as f64;
            b.push(Bar {
                time: monday + day * 86_400_000 + h * 3_600_000,
                open: c,
                high: c + 1.0,
                low: c - 1.0,
                close: c,
                quote_volume: None,
                volume: 1.0,
            });
        }
    }
    let (p, _) = run_fed("plot(request.security(syminfo.tickerid, \"D\", close))", &b, env);
    // The 15:30 bar closes the day: it shows the day's own close.
    assert_eq!(p[6], b[6].close);
    assert_eq!(p[13], b[13].close);
    // Earlier bars show the day before.
    assert_eq!(p[8], b[6].close);
    assert!(p[0].is_nan());
}

fn at(s: &str) -> i64 {
    s.parse::<jiff::Timestamp>().unwrap().as_millisecond()
}

/// `body`'s plots on `id`'s bars of `tf` opening at `times` (closes 1, 2, 3
/// …), the newest one finished.
fn run_on(id: &str, kind: &str, tz: &str, tf: &str, times: &[i64], ext: bool, body: &str) -> Vec<Vec<f64>> {
    let env = Env {
        tickerid: id.into(),
        kind: kind.into(),
        timezone: tz.into(),
        ..Env::default()
    };
    let bars: Vec<Bar> = times
        .iter()
        .enumerate()
        .map(|(i, t)| Bar {
            time: *t,
            open: i as f64,
            high: i as f64 + 2.0,
            low: i as f64,
            close: i as f64 + 1.0,
            quote_volume: None,
            volume: 1.0,
        })
        .collect();
    let s = compile(&format!("//@version=6\nindicator(\"T\")\n{body}"), "t.pine", env).unwrap();
    let mut inst = opentern_series::study::Instance::with_factory(s.meta(), &s.meta().default_inputs(), s.factory());
    inst.set_about(opentern_series::study::About {
        extended: ext,
        ..Default::default()
    });
    inst.recompute_with_last(&bars, &[], Timeframe::parse(tf).unwrap(), false);
    inst.out.plots.clone()
}

/// `time` and `time_close` of days and longer bars are their sessions': a
/// future's Tuesday opens on Monday at 18:00 New York and closes at 17:00.
#[test]
fn bars_open_and_close_with_their_sessions() {
    let ny = "America/New_York";
    let times = |id: &str, kind: &str, tz: &str, tf: &str, t: &str, ext: bool| {
        let p = run_on(id, kind, tz, tf, &[at(t)], ext, "plot(time)\nplot(time_close)");
        [p[0][0] as i64, p[1][0] as i64].map(|t| jiff::Timestamp::from_millisecond(t).unwrap().to_string())
    };
    let es = |tf: &str, t: &str| times("CME_MINI:ES1!", "futures", ny, tf, t, false);
    assert_eq!(
        es("1D", "2026-12-22T00:00:00Z"),
        ["2026-12-21T23:00:00Z", "2026-12-22T22:00:00Z"]
    );
    // Christmas week ends Thursday at 13:15.
    assert_eq!(
        es("1W", "2026-12-21T00:00:00Z"),
        ["2026-12-20T23:00:00Z", "2026-12-24T18:15:00Z"]
    );
    assert_eq!(es("4h", "2026-12-22T19:00:00Z")[1], "2026-12-22T22:00:00Z", "cut short");
    let eur = times("FX:EURUSD", "forex", "UTC", "1D", "2026-12-21T00:00:00Z", false);
    assert_eq!(eur, ["2026-12-20T22:00:00Z", "2026-12-21T22:00:00Z"]);
    let aapl = |tf: &str, t: &str, ext| times("NASDAQ:AAPL", "stock", ny, tf, t, ext);
    // With extended hours, 24h goes from 20:00 to 20:00.
    assert_eq!(aapl("24h", "2026-12-22T01:00:00Z", true)[1], "2026-12-23T01:00:00Z");
    assert_eq!(aapl("5h", "2026-12-22T19:00:00Z", true)[1], "2026-12-23T00:00:00Z");
    assert_eq!(aapl("5h", "2026-12-22T19:00:00Z", false)[1], "2026-12-22T21:00:00Z");
    // Two sessions: Friday the 18th and Monday.
    assert_eq!(aapl("2D", "2026-12-18T00:00:00Z", false)[1], "2026-12-21T21:00:00Z");
    assert_eq!(
        aapl("3D", "2026-12-10T00:00:00Z", false)[1],
        "2026-12-10T21:00:00Z",
        "a 3D bar's last day"
    );
    // An index named for no exchange, and a stock where IBKR has it listed.
    let ftse = times("TVC:UKX", "index", "Europe/London", "1D", "2026-12-22T00:00:00Z", false);
    assert_eq!(ftse[1], "2026-12-22T16:30:00Z");
    let vod = times(
        "IBKR:VOD.LSE",
        "stock",
        "Europe/London",
        "1D",
        "2026-12-22T00:00:00Z",
        false,
    );
    assert_eq!(vod[1], "2026-12-22T16:30:00Z");
}

/// A day asked for from hour bars is done with its last one, for pairs and
/// futures too, not with the next day's first.
#[test]
fn a_futures_day_ends_at_1700() {
    let body = "plot(request.security(syminfo.tickerid, \"D\", close))";
    // Monday 14 to Wednesday 16 Dec 2026: 23 bars a day from 18:00.
    let hours = |first: &str, n: i64| -> Vec<i64> {
        (0..3)
            .flat_map(|d| (0..n).map(move |h| (d * 24 + h) * 3_600_000))
            .map(|t| t + at(first))
            .collect()
    };
    let t = hours("2026-12-13T23:00:00Z", 23);
    let p = &run_on("CME_MINI:ES1!", "futures", "America/New_York", "1h", &t, false, body)[0];
    assert_eq!((p[22], p[23], p[45]), (23.0, 23.0, 46.0));
    let t = hours("2026-12-13T22:00:00Z", 24);
    let p = &run_on("FX:EURUSD", "forex", "UTC", "1h", &t, false, body)[0];
    assert_eq!((p[23], p[24], p[47]), (24.0, 24.0, 48.0));
}

/// The last bar of a future's day and of a pair's is the session's last.
#[test]
fn a_session_ends_with_its_last_bar() {
    let body = "plot(session.islastbar ? 1 : 0)";
    let t: Vec<i64> = (0..24)
        .map(|h| at("2026-12-14T16:00:00Z") + h * 3_600_000)
        .filter(|t| t % 86_400_000 != 22 * 3_600_000)
        .collect();
    let last = |id: &str, kind: &str, tz: &str| {
        let p = run_on(id, kind, tz, "1h", &t, false, body).remove(0);
        let on: Vec<i64> = p.iter().zip(&t).filter(|(v, _)| **v == 1.0).map(|(_, t)| *t).collect();
        on
    };
    let five = vec![at("2026-12-14T21:00:00Z")];
    assert_eq!(last("CME_MINI:ES1!", "futures", "America/New_York"), five);
    assert_eq!(last("FX:EURUSD", "forex", "UTC"), five);
}

/// A future's evening is the next day's trading day, as TradingView has it,
/// and a session starts there for what a request runs too.
#[test]
fn a_futures_day_starts_in_the_evening() {
    // Monday 14 Dec 2026, 15:00 New York, to Tuesday 02:00, without 17:00.
    let t: Vec<i64> = (0..12)
        .filter(|h| *h != 2)
        .map(|h| at("2026-12-14T20:00:00Z") + h * 3_600_000)
        .collect();
    let body = "plot(time_tradingday)\nplot(request.security(syminfo.tickerid, \"60\", session.isfirstbar ? 1 : 0))";
    let p = run_on("CME_MINI:ES1!", "futures", "America/New_York", "1h", &t, false, body);
    let (mon, tue) = (at("2026-12-14T00:00:00Z") as f64, at("2026-12-15T00:00:00Z") as f64);
    assert_eq!(p[0][..3], [mon, mon, tue]);
    assert_eq!(p[0][10], tue);
    assert_eq!(p[1], [1.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]);
}

#[test]
fn enums() {
    let src = "//@version=6\nindicator(\"T\")\nenum Side\n    long = \"Long only\"\n    short\n    both = \"Both\"\nside = input.enum(Side.both, \"Side\")\nplot(side == Side.both ? 1 : side == Side.long ? 2 : 3)\nplot(str.length(str.tostring(Side.long)))";
    let s = compile(src, "t.pine", Env::default()).unwrap();
    let spec = &s.meta().inputs[0];
    assert!(matches!(spec.kind, opentern_series::study::InputKind::Choice(o) if o == ["Long only", "short", "Both"]));
    let mut st = s.study(&Inputs::default());
    let out = st.run(&bars(1), H1);
    assert_eq!((out.plots[0][0], out.plots[1][0]), (1.0, 9.0));
    let mut ins = Inputs::default();
    ins.set(spec.id, Value::Text("Long only".into()));
    let out = s.study(&ins).run(&bars(1), H1);
    assert_eq!(out.plots[0][0], 2.0);
    assert!(
        err("enum E\n    a\nplot(E.b == E.a ? 1 : 0)")
            .message
            .contains("no member")
    );
}

#[test]
fn libraries() {
    let lib = "//@version=6\nlibrary(\"Tools\")\nhalf(x) => x / 2\nexport avg2(float a, float b) => half(a + b)\nexport type Acc\n    float sum = 0\nexport method add(Acc self, float x) =>\n    self.sum += x\n    self.sum\nexport enum Mode\n    fast\n    slow = \"Slow\"";
    assert_eq!(crate::library_title(lib).as_deref(), Some("Tools"));
    let env = Env {
        libraries: vec![("Tools".into(), lib.into())],
        ..Env::default()
    };
    let src = "//@version=6\nindicator(\"T\")\nimport someone/Tools/1 as t\nvar a = t.Acc.new()\nplot(t.avg2(2, 4))\nplot(a.add(1))\nplot(t.Mode.slow == \"Slow\" ? 1 : 0)";
    let s = compile(src, "t.pine", env.clone()).unwrap_or_else(|e| panic!("{e}"));
    let out = s.study(&Inputs::default()).run(&bars(3), H1);
    assert_eq!(out.plots[0], vec![3.0; 3]);
    assert_eq!(out.plots[1], vec![1.0, 2.0, 3.0]);
    assert_eq!(out.plots[2], vec![1.0; 3]);
    // Library internals stay private; unknown libraries say so.
    let e = compile(&src.replace("t.avg2(2, 4)", "half(2)"), "t.pine", env)
        .err()
        .unwrap();
    assert!(e.message.contains("half"), "{e}");
    let e = compile(
        "//@version=6\nindicator(\"T\")\nimport a/Nope/1\nplot(1)",
        "t.pine",
        Env::default(),
    )
    .err()
    .unwrap();
    assert!(
        e.message.contains("no library a/Nope/1") && e.message.contains("libraries/a/Nope-1.pine"),
        "{e}"
    );
    assert_eq!(
        crate::libs::missing_library(&e.to_string()).as_deref(),
        Some("a/Nope/1")
    );
}

/// Libraries by version (`libraries/<Author>/<Name>-<version>.pine`): the
/// exact one, else the nearest with a note, and the old by-title ones still.
#[test]
fn user_library_versions() {
    use crate::libs::{missing_library, versioned_file, versioned_path};
    assert_eq!(
        versioned_path("libraries/jd/Kernels-2.pine").as_deref(),
        Some("jd/Kernels/2")
    );
    assert_eq!(
        versioned_path("libraries/jd/My-Lib-10.pine").as_deref(),
        Some("jd/My-Lib/10")
    );
    assert_eq!(versioned_path("libraries/Kernels-2.pine"), None);
    assert_eq!(versioned_path("ideas/jd/Kernels-2.pine"), None);
    assert_eq!(versioned_path("libraries/jd/Kernels.pine"), None);
    assert_eq!(
        versioned_file("jd/Kernels/2").as_deref(),
        Some("libraries/jd/Kernels-2.pine")
    );
    assert_eq!(versioned_file("../x/Kernels/2"), None);
    assert_eq!(versioned_file("jd/Kernels"), None);
    // Deeper folders aren't versions (a script there goes by its title).
    assert_eq!(versioned_path("libraries/jd/sub/Kernels-2.pine"), None);
    // Both ways agree: a version is plain digits.
    for v in ["+1", "01", " 1", "1.0", ""] {
        assert_eq!(versioned_file(&format!("jd/Kernels/{v}")), None, "{v:?}");
        assert_eq!(versioned_path(&format!("libraries/jd/Kernels-{v}.pine")), None, "{v:?}");
    }
    assert_eq!(versioned_file("jd/Kernels/-1"), None);
    for path in ["jd/Kernels/1", "jd/My-Lib/10", "jd/Kernels-/1", "a/b/0"] {
        let file = versioned_file(path).unwrap();
        assert_eq!(versioned_path(&file).as_deref(), Some(path));
    }
    let lib = |n: f64| format!("//@version=6\nlibrary(\"Kernels\")\nexport k() => {n}");
    let env = |libs: &[(&str, f64)]| Env {
        libraries: libs.iter().map(|(k, n)| (k.to_string(), lib(*n))).collect(),
        ..Env::default()
    };
    let run = |path: &str, env: Env| {
        let src = format!("//@version=6\nindicator(\"T\")\nimport {path} as k\nplot(k.k())");
        let mut study = compile(&src, "t.pine", env)?.study(&Inputs::default());
        let notes = study.logs().join("\n");
        Ok::<_, crate::Error>((study.run(&bars(1), H1).plots[0][0], notes))
    };
    let three = env(&[
        ("jd/Kernels/1", 1.0),
        ("jd/Kernels/2", 2.0),
        ("jd/Kernels/4", 4.0),
        ("Kernels", 9.0),
    ]);
    for (path, want, note) in [
        ("jd/Kernels/2", 2.0, ""),
        ("jd/Kernels/3", 4.0, "runs with jd/Kernels/4"),
        ("jd/Kernels/7", 4.0, "runs with jd/Kernels/4"),
        ("other/Kernels/1", 9.0, ""),
    ] {
        let (got, notes) = run(path, three.clone()).unwrap_or_else(|e| panic!("{path}: {e}"));
        assert_eq!(got, want, "{path}");
        assert!(notes.contains(note), "{path}: {notes}");
    }
    // Someone else's library of that name, with a note; none at all says
    // where to paste it.
    let (got, notes) = run("other/Kernels/1", env(&[("jd/Kernels/2", 2.0)])).unwrap();
    assert_eq!((got, notes.contains("runs with jd/Kernels/2")), (2.0, true));
    let e = run("jd/Nope/2", three).err().unwrap();
    assert_eq!(missing_library(&e.to_string()).as_deref(), Some("jd/Nope/2"));
    // A bundled library comes first, but the user can add a version we lack.
    let e = run("PineCoders/Time/3", Env::default()).err().unwrap();
    assert_eq!(missing_library(&e.to_string()).as_deref(), Some("PineCoders/Time/3"));
    let (got, notes) = run("PineCoders/Time/3", env(&[("PineCoders/Time/3", 3.0)])).unwrap();
    assert_eq!((got, notes.as_str()), (3.0, ""));
}

#[test]
fn tradingview_ta_library() {
    // Every export of the bundled TradingView/ta/9 (which imports
    // TradingView/RelativeValue/3), aliased as `ta` beside the built-ins.
    let src = r#"//@version=6
indicator("TA lib")
import TradingView/ta/9 as ta
[up, dn] = ta.aroon(14)
[st, dir] = ta.supertrend(3, 10)
[st2, dir2] = ta.supertrend2(3, 10)
[k, d] = ta.stochFull(14, 3, 3)
[sk, sd] = ta.stochRsi(14, 14, 3, 3)
[dU, dL, dM] = ta.donchian(20)
[conv, base, lead1, lead2, lag] = ta.ichimoku()
[kvo, kvoSig] = ta.kvo(34, 55, 13)
[vip, vim] = ta.vi(14)
[tr, trSig, trHist] = ta.trix(close, 18, 9)
[vs, vsUp] = ta.vStop(close, 20, 2)
[vs2, vs2Up] = ta.vStop2(close, 20, 2)
[fUp, fDn] = ta.williamsFractal(2)
[cv, pv, rv] = ta.relativeVolume(5, "D", true, false)
[rwiH, rwiL] = ta.rwi(14)
[upV, dnV, dV] = ta.requestUpAndDownVolume("15")
[oV, hV, lV, cV] = ta.requestVolumeDelta("15", "D")
plot(ta.ao())
plot(ta.atr2(14))
plot(ta.cagr(time[50], close[50], time, close))
plot(ta.changePercent(close, close[1]))
plot(ta.coppock(close, 14, 11, 10))
plot(ta.dema(close, 9))
plot(ta.dema2(close, 9))
plot(ta.ema2(close, 9))
plot(ta.dm(14))
plot(ta.eom(14))
plot(ta.frama(close, 16))
plot(ta.ft(close, 9))
plot(ta.highestSince(ta.change(close) > 0))
plot(ta.lowestSince(ta.change(close) < 0))
plot(ta.ht(close))
plot(ta.ift(ta.rsi(close, 14) / 50 - 1))
plot(ta.pzo(14))
plot(ta.rma2(close, 14))
plot(ta.rms(close, 14))
plot(ta.stc(close, 23, 50, 10, 3, 3))
plot(ta.t3(close, 5))
plot(ta.t3Alt(close, 5))
plot(ta.tema(close, 9))
plot(ta.tema2(close, 9))
plot(ta.trima(close, 9))
plot(ta.szo(close, 14))
plot(ta.uo(7, 14, 28))
plot(ta.vhf(close, 28))
plot(ta.vzo(14))
plot(ta.wpo(14))
plot(up)
plot(st)
plot(st2)
plot(k)
plot(sk)
plot(dU)
plot(conv)
plot(kvo)
plot(vip)
plot(tr)
plot(vs)
plot(vs2)
plot(fUp ? 1 : 0)
plot(rv)
plot(rwiH)
plot(ta.dema(close, 9) - (2 * ta.ema(close, 9) - ta.ema(ta.ema(close, 9), 9)))
"#;
    let s = compile(src, "t.pine", Env::default()).unwrap_or_else(|e| panic!("{e}"));
    let mut st = s.study(&Inputs::default());
    // Wide bars, so wpo's asin(close[1] / high) stays defined.
    let wide: Vec<Bar> = bars(400)
        .into_iter()
        .map(|b| Bar {
            high: b.high + 5.0,
            low: b.low - 5.0,
            ..b
        })
        .collect();
    let out = st.run(&wide, H1);
    assert!(st.error().is_none(), "{:?}", st.error());
    let plots = &out.plots;
    // Every plot gets values once warmed up.
    for (i, p) in plots.iter().enumerate() {
        assert!(p.iter().any(|v| v.is_finite()), "plot {i} is all na");
    }
    // The library's DEMA is the textbook formula, next to the built-in `ta.ema`.
    let dema_diff = &plots[plots.len() - 1];
    assert!(dema_diff.iter().filter(|v| v.is_finite()).all(|v| v.abs() < 1e-9));

    // A version that isn't bundled gets the next one up, and the log says so.
    let older = compile(
        "//@version=6\nindicator(\"T\")\nimport TradingView/ta/11 as t\nplot(t.dema(close, 9))",
        "t.pine",
        Env::default(),
    )
    .unwrap();
    let study = older.study(&Inputs::default());
    assert!(study.logs()[0].contains("TradingView/ta/12"), "{:?}", study.logs());
    // Another library's says which versions there are.
    let e = compile(
        "//@version=6\nindicator(\"T\")\nimport TradingView/Color/9 as c\nplot(close)",
        "t.pine",
        Env::default(),
    )
    .err()
    .unwrap();
    assert!(e.message.contains("TradingView/Color/2"), "{e}");
}

const VSTOP: &str = "volStop(src, atrlen, atrfactor) =>
    if not na(src)
        var max     = src
        var min     = src
        var uptrend = true
        var float stop    = na
        atrM        = nz(ta.atr(atrlen) * atrfactor, ta.tr)
        max         := math.max(max, src)
        min         := math.min(min, src)
        stop        := nz(uptrend ? math.max(stop, max - atrM) : math.min(stop, min + atrM), src)
        uptrend     := src - stop >= 0.0
        if uptrend != nz(uptrend[1], true)
            max    := src
            min    := src
            stop   := uptrend ? max - atrM : min + atrM
        [stop, uptrend]
[c, up] = volStop(close, 20, 2.0)";

#[test]
fn tradingview_ta_matches_builtins() {
    // (library call, the same thing from built-ins, exact from the start).
    // The library's "alternate" versions (series lengths) and vStop seed
    // differently, so they only have to agree once warmed up.
    let pairs: &[(&str, &str, bool)] = &[
        ("[a, b] = t.supertrend(3, 10)", "[c, d] = ta.supertrend(3, 10)", true),
        ("[a, b] = t.supertrend2(3, 10)", "[c, d] = ta.supertrend(3, 10)", false),
        ("a = t.ao()", "c = ta.sma(hl2, 5) - ta.sma(hl2, 34)", true),
        ("a = t.atr2(14)", "c = ta.atr(14)", false),
        ("a = t.rma2(close, 14)", "c = ta.rma(close, 14)", false),
        ("a = t.ema2(close, 14)", "c = ta.ema(close, 14)", false),
        (
            "a = t.tema(close, 9)",
            "e1 = ta.ema(close, 9)\ne2 = ta.ema(e1, 9)\nc = 3 * (e1 - e2) + ta.ema(e2, 9)",
            true,
        ),
        ("a = t.trima(close, 10)", "c = ta.sma(ta.sma(close, 5), 6)", true),
        (
            "[a, b] = t.vi(14)",
            "vp = math.sum(math.abs(high - low[1]), 14)\nst = math.sum(ta.atr(1), 14)\nc = vp / st",
            true,
        ),
        (
            "[a, b] = t.stochRsi(14, 14, 3, 3)",
            "r = ta.rsi(close, 14)\nc = ta.sma(ta.stoch(r, r, r, 14), 3)",
            true,
        ),
        (
            "[a, b] = t.aroon(14)",
            "c = 100 * (ta.highestbars(high, 15) + 14) / 14",
            true,
        ),
        (
            "a = t.coppock(close, 14, 11, 10)",
            "c = ta.wma(ta.roc(close, 14) + ta.roc(close, 11), 10)",
            true,
        ),
        ("[a, b] = t.vStop(close, 20, 2)", VSTOP, false),
        (
            "a = t.uo(7, 14, 28)",
            "h_ = math.max(high, close[1])\nl_ = math.min(low, close[1])\nbp = close - l_\ntr_ = h_ - l_\nav(n) => math.sum(bp, n) / math.sum(tr_, n)\nc = 100 * (4 * av(7) + 2 * av(14) + av(28)) / 7",
            true,
        ),
        (
            "[a, b, x] = t.trix(close, 18, 9)",
            "c = ta.roc(ta.ema(ta.ema(ta.ema(close, 18), 18), 18), 1)",
            true,
        ),
        ("[a, b, x] = t.donchian(20)", "c = ta.highest(20)", true),
        (
            "[a, b, x, y, z] = t.ichimoku()",
            "c = math.avg(ta.highest(9), ta.lowest(9))",
            true,
        ),
    ];
    for (lib, built, exact) in pairs {
        let src =
            format!("//@version=6\nindicator(\"T\")\nimport TradingView/ta/9 as t\n{lib}\n{built}\nplot(a)\nplot(c)");
        let s = compile(&src, "t.pine", Env::default()).unwrap_or_else(|e| panic!("{lib}: {e}"));
        let out = s.study(&Inputs::default()).run(&bars(400), H1);
        let from = if *exact { 0 } else { 300 };
        for (i, (x, y)) in out.plots[0].iter().zip(&out.plots[1]).enumerate().skip(from) {
            if x.is_finite() && y.is_finite() {
                assert!((x - y).abs() <= 1e-9 * y.abs().max(1.0), "{lib}: bar {i}: {x} vs {y}");
            }
        }
        let both = out.plots[0]
            .iter()
            .zip(&out.plots[1])
            .filter(|(x, y)| x.is_finite() && y.is_finite())
            .count();
        assert!(both > 300, "{lib}: only {both} bars to compare");
    }
}

#[test]
fn plot_display_masks_keep_the_value_and_accept_bound_arguments() {
    use opentern_series::study::Display;
    let script = compile(
        r#"//@version=6
indicator("Display")
mixed = display.status_line + display.data_window
plot(close)
plot(close, display=display.all)
plot(close, display=display.none)
plot(close, display=display.pane)
plot(close, display=display.status_line)
plot(close, display=display.data_window)
plot(close, display=display.price_scale)
plot(close, display=display.all - display.pane)
plot(close, display=display.all - display.status_line)
plot(close, display=display.all - display.data_window)
plot(close, display=display.all - display.price_scale)
plot(close, display=mixed)
plot(close, display=display.price_scale + display.status_line)
plot(close, "positional", color.green, 1, plot.style_line, false, 0, 0, false, true, 5, display.data_window)
plot(close, display=(mixed + display.pane) - display.status_line)
"#,
        "display.pine",
        Env::default(),
    )
    .unwrap();
    let expected = [
        Display::ALL,
        Display::ALL,
        Display::NONE,
        Display::PANE,
        Display::STATUS_LINE,
        Display::DATA_WINDOW,
        Display::PRICE_SCALE,
        Display::ALL.without(Display::PANE),
        Display::ALL.without(Display::STATUS_LINE),
        Display::ALL.without(Display::DATA_WINDOW),
        Display::ALL.without(Display::PRICE_SCALE),
        Display::STATUS_LINE.union(Display::DATA_WINDOW),
        Display::PRICE_SCALE.union(Display::STATUS_LINE),
        Display::DATA_WINDOW,
        Display::PANE.union(Display::DATA_WINDOW),
    ];
    let b = bars(8);
    let out = script.study(&Inputs::default()).run(&b, H1);
    for ((spec, values), expected) in script.meta().plots.iter().zip(&out.plots).zip(expected) {
        assert_eq!(spec.display(), expected);
        assert!(values.iter().zip(&b).all(|(value, bar)| *value == bar.close));
    }
}

#[test]
fn plot_properties_and_styles_survive_compilation() {
    use opentern_series::study::{Display, Format, LineStyle, PlotStyle};
    let script = compile(
        r#"//@version=6
indicator("Properties", overlay=false, precision=4)
last = input.int(2, "Last")
plot(close, "full", color.green, 2, plot.style_stepline_diamond, true, 11, 3, false, false, last, display.pane, format.percent, 3, true, plot.linestyle_dashed)
plot(close, style=plot.style_steplinebr)
plot(close, style=plot.style_areabr, format=format.volume, precision=8)
plot(close, style=plot.style_area)
plot(close, style=plot.style_cross, join=true)
"#, "properties.pine", Env::default()
    ).unwrap();
    let meta = script.meta();
    let p = &meta.plots[0];
    let opts = p.options.as_ref().unwrap();
    assert_eq!(p.style, PlotStyle::StepLineDiamond);
    assert_eq!(meta.plots[1].style, PlotStyle::StepLineBr);
    assert_eq!(meta.plots[2].style, PlotStyle::AreaBr);
    assert_eq!(meta.plots[3].style, PlotStyle::Area);
    assert!(meta.plots[4].options.as_ref().unwrap().join);
    assert_eq!(p.base, 11.0);
    assert!(opts.trackprice && !p.editable());
    assert_eq!(p.display(), Display::PANE);
    assert_eq!(opts.linestyle, LineStyle::Dashed);
    assert_eq!(p.pane(9), 0);
    assert_eq!(meta.plots[1].pane(9), 9);
    assert_eq!(p.format(meta.format), Format::Percent(3));
    assert_eq!(meta.plots[2].format(meta.format), Format::Volume);
    let mut inputs = meta.default_inputs();
    assert_eq!(meta.offset(0, &inputs), 3);
    assert!(!p.shows_source(5, 8, &inputs));
    assert!(p.shows_source(6, 8, &inputs));
    inputs
        .values
        .insert("last".into(), opentern_series::study::Value::Int(1));
    assert!(!p.shows_source(6, 8, &inputs));
    assert!(p.shows_source(7, 8, &inputs));
    assert_eq!(script.study(&inputs).run(&bars(8), H1).plots[0].len(), 8);
}

#[test]
fn shapes_arrows_and_candles_keep_series_and_independent_colors() {
    use opentern_series::study::{Display, Format};
    let script = compile(
        r#"//@version=6
indicator("Glyphs")
t = bar_index % 2 == 0 ? color.red : color.green
plotchar(bar_index, char="X", text="note", textcolor=t, display=display.status_line + display.data_window)
plotshape(bar_index - 2, text="word", textcolor=t)
x = bar_index == 3 ? na : bar_index - 1
plotarrow(x, colorup=t, colordown=t, minheight=4, maxheight=24, show_last=3, display=display.pane + display.data_window, force_overlay=true)
plotcandle(bar_index == 1 ? na : open, high, low, close, color=t, wickcolor=color.blue, bordercolor=t, show_last=2, display=display.pane, precision=3, force_overlay=true)
plotbar(open, high, low, close, color=t, display=display.data_window, format=format.volume)
"#, "glyphs.pine", Env::default()
    ).unwrap();
    let meta = script.meta();
    let out = script.study(&Inputs::default()).run(&bars(4), H1);
    assert_eq!(out.plots[0], [0.0, 1.0, 2.0, 3.0]);
    assert_eq!(out.plots[1], [-2.0, -1.0, 0.0, 1.0]);
    assert_eq!(meta.plots[0].options.as_ref().unwrap().character.as_deref(), Some("X"));
    assert_eq!(out.auxiliary[0], out.auxiliary[1]);
    assert_ne!(
        out.auxiliary[0].as_ref().unwrap()[0][0],
        out.auxiliary[0].as_ref().unwrap()[1][0]
    );
    let arrow = meta.plots[2].options.as_ref().unwrap().arrow.unwrap();
    assert_eq!((arrow.min, arrow.max), (4.0, 24.0));
    assert!(arrow.up && !meta.plots[3].options.as_ref().unwrap().arrow.unwrap().up);
    assert_eq!(out.plots[2][2], 1.0);
    assert_eq!(out.plots[3][0], -1.0);
    for i in [1, 3] {
        assert!(out.plots[2][i].is_nan() && out.plots[3][i].is_nan());
    }
    assert_eq!(meta.plots[2].display(), Display::PANE.union(Display::DATA_WINDOW));
    assert_eq!(meta.plots[2].pane(2), 0);
    let actual_color = |p: usize, i: usize| {
        if out.raw[p][i] == 0 {
            meta.plots[p].colors[out.colors[p][i] as usize].1.0
        } else {
            out.raw[p][i]
        }
    };
    assert_eq!(actual_color(2, 2), 0xF23645FF);
    assert_eq!(actual_color(3, 0), 0xF23645FF);
    assert_ne!(actual_color(2, 2), actual_color(2, 1));
    assert!(out.plots[4][1].is_nan());
    assert_eq!(out.plots[5][1], bars(4)[1].high);
    assert_ne!(
        out.auxiliary[4].as_ref().unwrap()[0][0],
        out.auxiliary[4].as_ref().unwrap()[0][1]
    );
    assert_eq!(
        out.auxiliary[4].as_ref().unwrap()[0][0],
        out.auxiliary[4].as_ref().unwrap()[1][0]
    );
    assert_ne!(
        out.auxiliary[4].as_ref().unwrap()[0][1],
        out.auxiliary[4].as_ref().unwrap()[1][1]
    );
    assert_eq!(meta.plots[4].pane(2), 0);
    assert_eq!(meta.plots[4].format(meta.format), Format::Fixed(3));
    assert_eq!(meta.plots[8].format(meta.format), Format::Volume);
}

#[test]
fn plot_options_follow_changed_inputs_without_recompiling() {
    use opentern_series::study::{Display, Format, Instance, LineStyle, Value};
    let script = compile(
        r#"//@version=6
indicator("Inputs")
enabled = input.bool(false, "Enabled")
count = input.int(1, "Count")
d = enabled ? display.pane + display.status_line : display.data_window
plot(close, display=d, show_last=count * 2, editable=enabled, trackprice=enabled,
     histbase=count, join=enabled, precision=count, linestyle=enabled ? plot.linestyle_dotted : plot.linestyle_solid)
"#,
        "inputs.pine",
        Env::default(),
    )
    .unwrap();
    let meta = script.meta();
    let original = Instance::with_factory(meta, &meta.default_inputs(), script.factory());
    let p = original.plot_spec(0);
    assert_eq!(p.display(), Display::DATA_WINDOW);
    assert!(!p.editable());
    assert!(!p.shows_source(2, 5, &original.inputs));
    let mut inputs = original.inputs.clone();
    inputs.set("enabled", Value::Bool(true));
    inputs.set("count", Value::Int(2));
    let changed = original.with_inputs(&inputs);
    let p = changed.plot_spec(0);
    assert_eq!(p.display(), Display::PANE.union(Display::STATUS_LINE));
    assert!(p.editable());
    assert!(p.shows_source(2, 5, &changed.inputs));
    assert_eq!(p.base, 2.0);
    assert_eq!(p.format(meta.format), Format::Fixed(2));
    let options = p.options.as_ref().unwrap();
    assert!(options.trackprice && options.join);
    assert_eq!(options.linestyle, LineStyle::Dotted);
}

#[test]
fn plot_width_style_and_shape_metadata_follow_input_changes() {
    use opentern_series::study::{Instance, Location, PlotStyle, ShapeKind, Value};

    let script = compile(
        r#"//@version=6
indicator("Input plots")
wide = input.bool(false, "Wide")
glyph = input.string("X", "Glyph")
plot(close, linewidth=wide ? 4 : 1, style=wide ? plot.style_linebr : plot.style_line)
plotshape(close, style=wide ? shape.diamond : shape.circle, location=wide ? location.absolute : location.top)
plotchar(close, char=glyph, location=wide ? location.bottom : location.abovebar)
"#,
        "input_plots.pine",
        Env::default(),
    )
    .unwrap();
    let meta = script.meta();
    let original = Instance::with_factory(meta, &meta.default_inputs(), script.factory());
    let mut inputs = original.inputs.clone();
    inputs.set("wide", Value::Bool(true));
    inputs.set("glyph", Value::Text("Y".into()));
    let updated = original.with_inputs(&inputs);

    let props = |study: &Instance| {
        let line = study.plot_spec(0);
        let shape = study.plot_spec(1).shape.as_ref().unwrap();
        let char_spec = study.plot_spec(2);
        let glyph = char_spec
            .options
            .as_ref()
            .unwrap()
            .character
            .as_deref()
            .unwrap()
            .to_string();
        (
            line.width,
            line.style,
            shape.kind,
            shape.location,
            glyph,
            char_spec.shape.as_ref().unwrap().location,
        )
    };
    assert_eq!(
        props(&original),
        (
            1,
            PlotStyle::Line,
            ShapeKind::Circle,
            Location::Top,
            "X".into(),
            Location::AboveBar
        )
    );
    assert_eq!(
        props(&updated),
        (
            4,
            PlotStyle::LineBr,
            ShapeKind::Diamond,
            Location::Absolute,
            "Y".into(),
            Location::Bottom
        )
    );
}

#[test]
fn general_plot_offsets_follow_inputs_and_reject_series() {
    use opentern_series::study::{Instance, Value};

    let script = compile(
        r#"//@version=6
indicator("Shift")
left = input.int(2, "Left")
right = input.int(3, "Right")
center = input.bool(true, "Center")
shift = switch center
    true => -(left + right * 2)
    => right
plot(close, offset=shift)
plotshape(close, offset=center ? -left * right : 0)
plotchar(close, offset=left + right)
plotarrow(close, offset=center ? right : left)
"#,
        "shift.pine",
        Env::default(),
    )
    .unwrap();
    let meta = script.meta();
    let original = Instance::with_factory(meta, &meta.default_inputs(), script.factory());
    let offsets = |study: &Instance| (0..5).map(|p| study.plot_offset(p)).collect::<Vec<_>>();
    assert_eq!(offsets(&original), [-8, -6, 5, 3, 3]);
    let mut inputs = original.inputs.clone();
    inputs.set("left", Value::Int(7));
    inputs.set("right", Value::Int(5));
    assert_eq!(offsets(&original.with_inputs(&inputs)), [-17, -35, 12, 5, 5]);
    inputs.set("center", Value::Bool(false));
    assert_eq!(offsets(&original.with_inputs(&inputs)), [5, 0, 12, 7, 7]);

    for expression in [
        "int(close)",
        "input.int(2) + bar_index",
        "input.source(close)",
        "true ? 0 : bar_index",
    ] {
        let source = format!("//@version=6\nindicator(\"Bad offset\")\nplot(close, offset={expression})");
        assert!(
            compile(&source, "bad_offset.pine", Env::default()).is_err(),
            "{expression}"
        );
    }
}

#[test]
fn corpus_dpo_centering_updates_offset_without_recompile() {
    use opentern_series::study::{Instance, Value};

    let source = include_str!("../tests/corpus/dpo.pine");
    let script = compile(source, "dpo.pine", Env::default()).unwrap();
    let meta = script.meta();
    let original = Instance::with_factory(meta, &meta.default_inputs(), script.factory());
    assert_eq!(original.plot_offset(0), 0);
    let mut inputs = original.inputs.clone();
    inputs.set("centered", Value::Bool(true));
    assert_eq!(original.with_inputs(&inputs).plot_offset(0), -11);
    inputs.set("length", Value::Int(10));
    assert_eq!(original.with_inputs(&inputs).plot_offset(0), -6);
    inputs.set("centered", Value::Bool(false));
    assert_eq!(original.with_inputs(&inputs).plot_offset(0), 0);
}

#[test]
fn display_inputs_resolve_directly_and_through_immutable_vars() {
    use opentern_series::study::{Display, Instance, Value};

    let script = compile(
        r#"//@version=6
indicator("Display inputs")
show = input.bool(false, "Show")
var plotDisplay = show ? display.all : display.status_line
var fillDisplay = show ? display.all : display.none
p1 = plot(close, display=plotDisplay)
p2 = plot(close + 1, display=plotDisplay)
plot(open, display=show ? display.all : display.status_line)
fill(p1, p2, display=fillDisplay)
fill(p1, p2, display=show ? display.all : display.none)
"#,
        "display_inputs.pine",
        Env::default(),
    )
    .unwrap();
    let meta = script.meta();
    let mut study = Instance::with_factory(meta, &meta.default_inputs(), script.factory());
    for show in [false, true, false] {
        let mut inputs = study.inputs.clone();
        inputs.set("show", Value::Bool(show));
        study = study.with_inputs(&inputs);
        for pi in 0..3 {
            let display = study.plot_spec(pi).display();
            assert_eq!(display.contains(Display::PANE), show);
            assert!(display.contains(Display::STATUS_LINE));
        }
        assert_eq!(study.fill_visible(0), show);
        assert_eq!(study.fill_visible(1), show);
        assert!(!meta.fills[0].visible);
    }
}

#[test]
fn reassigned_var_is_not_a_fixed_input_expression() {
    use opentern_series::study::{Display, Instance, Value};

    let script = compile(
        r#"//@version=6
indicator("Mutable display")
show = input.bool(false, "Show")
var mask = show ? display.all : display.status_line
if bar_index > 0
    mask := display.none
plot(close, display=mask)
plot(mask == display.none ? 1 : 0)
"#,
        "mutable_display.pine",
        Env::default(),
    )
    .unwrap();
    let meta = script.meta();
    let mut inputs = meta.default_inputs();
    for show in [false, true] {
        inputs.set("show", Value::Bool(show));
        let study = Instance::with_factory(meta, &inputs, script.factory());
        assert_eq!(study.plot_spec(0).display(), Display::ALL);
        let out = script.study(&inputs).run(&bars(3), H1);
        assert_eq!(out.plots[1], [0.0, 1.0, 1.0]);
    }

    let source = r#"//@version=6
indicator("Mutable offset")
var shift = input.int(1)
if bar_index > 0
    shift += 1
plot(close, offset=shift)
"#;
    let err = compile(source, "mutable_offset.pine", Env::default()).err().unwrap();
    assert!(err.to_string().contains("offset"));
}

/// Every value the editor offers is one the engine knows: a script that
/// reads it compiles (functions are checked by name: they're the natives).
#[test]
fn completions_are_real() {
    let all = crate::completions();
    assert!(
        all.iter()
            .any(|c| c.name == "ta.sma" && c.params.is_some_and(|p| p.contains(&"length")))
    );
    assert!(all.iter().any(|c| c.name == "barstate.islast" && c.params.is_none()));
    assert!(all.iter().any(|c| c.name == "color.red"));
    for c in all.iter().filter(|c| c.params.is_none()) {
        let src = format!("//@version=6\nindicator(\"t\")\nx = {}\nplot(0)\n", c.name);
        if let Err(e) = compile(&src, "t.pine", Env::default()) {
            panic!("{}: {}", c.name, e.message);
        }
    }
}

/// The debugger's view: every top-level variable by name, and its value
/// after each bar, stepped one bar at a time as the debugger does.
#[test]
fn variables_bar_by_bar() {
    let src = "//@version=6\nindicator(\"d\")\nlen = input.int(3)\nvar int count = 0\ncount += 1\navg = ta.sma(close, len)\nup = close > open\nlabelText = str.tostring(count)\nxs = array.from(1, 2, 3)\nplot(avg)\n";
    let script = compile(src, "d.pine", Env::default()).unwrap();
    let mut inst = Instance::with_factory(script.meta(), &script.meta().default_inputs(), script.factory());
    let b = bars(20);
    let tf = Timeframe::new(1, Unit::Hour);
    let sess = vec![false; b.len()];
    let mut seen = Vec::new();
    for k in 1..=b.len() {
        inst.update_with_last(&b[..k], &sess[..k], tf, false);
        let st = inst
            .latest_state()
            .and_then(|s| s.downcast_ref::<crate::PineStudy>())
            .unwrap();
        if k == 1 {
            let names: Vec<String> = st.variables().into_iter().map(|(n, _)| n).collect();
            assert_eq!(names, ["len", "count", "avg", "up", "labelText", "xs"]);
        }
        seen.push(st.values());
    }
    assert_eq!(seen[0][1], "1");
    assert_eq!(seen[19][1], "20", "var keeps counting");
    assert_eq!(seen[0][2], "na", "no average on the first bar");
    let avg: f64 = seen[2][2].parse().unwrap();
    let want = (b[0].close + b[1].close + b[2].close) / 3.0;
    assert!((avg - want).abs() < 1e-6, "{avg} vs {want}");
    assert!(seen[5][3] == "true" || seen[5][3] == "false");
    assert_eq!(seen[4][4], "5");
    assert_eq!(seen[4][5], "[1, 2, 3]");
}

#[test]
fn window_replay_linear_regression_in_loop() {
    let v = plot(
        "x = float(bar_index)
s = 0.0
for length = 3 to 5
    s += ta.linreg(x, length, 0) - ta.linreg(x, length, 1)
plot(s)",
        30,
    );
    assert!(v[..4].iter().all(|x| x.is_nan()), "warm-up: {v:?}");
    for x in &v[4..] {
        assert!((x - 3.0).abs() < 1e-10, "expected three unit slopes, got {x}");
    }
}

#[test]
fn window_replay_loop_matches_unrolled_calls() {
    for range in ["3 to 5", "5 to 3"] {
        let out = run(
            &format!("s = 0.0
for length = {range}
    s += ta.linreg(close, length, 0) - ta.linreg(close, length, 1)
plot(s)
plot(ta.linreg(close, 3, 0) - ta.linreg(close, 3, 1) + ta.linreg(close, 4, 0) - ta.linreg(close, 4, 1) + ta.linreg(close, 5, 0) - ta.linreg(close, 5, 1))"),
            150,
        );
        for (i, (a, b)) in out[0].iter().zip(&out[1]).enumerate() {
            assert!(
                a.is_nan() && b.is_nan() || (a - b).abs() < 1e-9,
                "{range}, bar {i}: {a} vs {b}"
            );
        }
    }
}

#[test]
fn window_replay_repeated_length_and_changing_length() {
    let out = run(
        "length = bar_index % 2 == 0 ? 3 : 5
s = 0.0
for i = 0 to 2
    s += ta.sma(close, length)
plot(s / 3)
a = ta.sma(close, 3)
b = ta.sma(close, 5)
plot(length == 3 ? a : b)",
        5_100,
    );
    for (i, (a, b)) in out[0].iter().zip(&out[1]).enumerate() {
        assert!(a.is_nan() && b.is_nan() || (a - b).abs() < 1e-10, "bar {i}: {a} vs {b}");
    }
}

#[test]
fn window_replay_forming_bar_rolls_back() {
    let src = r#"//@version=6
indicator("Window")
s = 0.0
for length = 3 to 5
    s += ta.linreg(close, length, 0)
plot(s)
plot(ta.linreg(close, 3, 0) + ta.linreg(close, 4, 0) + ta.linreg(close, 5, 0))"#;
    let script = compile(src, "window.pine", Env::default()).unwrap();
    let meta = script.meta();
    let mut inst = Instance::with_factory(meta, &meta.default_inputs(), script.factory());
    let mut b = bars(15);
    let mut sess = vec![false; b.len()];
    inst.recompute(&b, &sess, H1);
    for _ in 0..4 {
        b.last_mut().unwrap().close += 0.5;
        inst.update(&b, &sess, H1);
        let mut fresh = script.study(&Inputs::default());
        let historical = fresh.run(&b, H1);
        let i = b.len() - 1;
        assert!((inst.out.plots[0][i] - inst.out.plots[1][i]).abs() < 1e-9);
        assert!((inst.out.plots[0][i] - historical.plots[0][i]).abs() < 1e-9);
    }
    let mut next = *b.last().unwrap();
    next.time += 3_600_000;
    b.push(next);
    sess.push(false);
    inst.update(&b, &sess, H1);
    let i = b.len() - 1;
    assert!((inst.out.plots[0][i] - inst.out.plots[1][i]).abs() < 1e-9);
}

#[test]
fn calls_in_a_loop_start_from_the_bar_each_pass() {
    // Fixed lengths, a function holding the call, and a while loop: every
    // pass gives what one call outside the loop gives.
    let out = run(
        "f(x) => ta.ema(x, 4) + ta.change(x)
a = 0.0
b = 0.0
c = 0.0
for i = 0 to 2
    a += ta.sma(close, 4) + ta.highest(close, 4)
    b += f(close)
k = 0
while k < 3
    c += ta.rsi(close, 5) + math.sum(volume, 3) + fixnan(close)
    k += 1
plot(a / 3)
plot(ta.sma(close, 4) + ta.highest(close, 4))
plot(b / 3)
plot(f(close))
plot(c / 3)
plot(ta.rsi(close, 5) + math.sum(volume, 3) + fixnan(close))",
        120,
    );
    for (p, q) in [(0, 1), (2, 3), (4, 5)] {
        for (i, (a, b)) in out[p].iter().zip(&out[q]).enumerate() {
            assert!(
                a.is_nan() && b.is_nan() || (a - b).abs() < 1e-9,
                "plot {p}, bar {i}: {a} vs {b}"
            );
        }
    }
}

#[test]
fn a_loop_keeps_the_last_pass_of_each_bar() {
    // Different inputs on each pass: the next bar sees only the last one,
    // as `x[1]` would.
    let out = run(
        "s = 0.0
for i = 1 to 3
    s := ta.change(close * i)
plot(s)
plot(ta.change(close * 3))",
        40,
    );
    for (i, (a, b)) in out[0].iter().zip(&out[1]).enumerate() {
        assert!(a.is_nan() && b.is_nan() || (a - b).abs() < 1e-9, "bar {i}: {a} vs {b}");
    }
}

#[test]
fn random_numbers_in_a_loop_still_differ() {
    let v = plot(
        "a = array.new<float>()
for i = 0 to 2
    a.push(math.random(0, 1, 7))
plot(a.get(0) != a.get(1) and a.get(1) != a.get(2) ? 1 : 0)",
        5,
    );
    assert!(v.iter().all(|x| *x == 1.0), "{v:?}");
}

#[test]
fn calls_in_a_loop_on_a_forming_bar() {
    let src = r#"//@version=6
indicator("Loop")
s = 0.0
for i = 0 to 2
    s += ta.ema(close, 4)
plot(s / 3)
plot(ta.ema(close, 4))"#;
    let script = compile(src, "loop.pine", Env::default()).unwrap();
    let meta = script.meta();
    let mut inst = Instance::with_factory(meta, &meta.default_inputs(), script.factory());
    let mut b = bars(15);
    let mut sess = vec![false; b.len()];
    inst.recompute(&b, &sess, H1);
    for _ in 0..3 {
        b.last_mut().unwrap().close += 0.5;
        inst.update(&b, &sess, H1);
        let i = b.len() - 1;
        assert!((inst.out.plots[0][i] - inst.out.plots[1][i]).abs() < 1e-9);
    }
    let mut next = *b.last().unwrap();
    next.time += 3_600_000;
    b.push(next);
    sess.push(false);
    inst.update(&b, &sess, H1);
    let i = b.len() - 1;
    assert!((inst.out.plots[0][i] - inst.out.plots[1][i]).abs() < 1e-9);
}

/// `request.security` on another market counts that market's days and 4h
/// bars as its own chart would (issue #122): a pair's from 17:00 New York
/// sharp, a future's from its day's first bar, whatever the chart is.
#[test]
fn security_counts_another_markets_day_as_its_chart_does() {
    // Monday 2026-12-14 00:00 UTC (Sunday 19:00 New York), 48 hourly bars.
    let mon = 1_765_670_400_000;
    let h = 3_600_000;
    let b: Vec<Bar> = (0..48)
        .map(|i| Bar {
            time: mon + i * h,
            open: 1.0,
            high: 1.0,
            low: 1.0,
            close: 1.0,
            quote_volume: None,
            volume: 1.0,
        })
        .collect();
    let env = |id: &str, kind: &str| Env {
        tickerid: id.into(),
        kind: kind.into(),
        timezone: "Etc/UTC".into(),
        ..Env::default()
    };
    let feed = |e: &Env, sym: &str| {
        e.feeds
            .write()
            .unwrap()
            .insert(crate::feed_key(sym, H1), std::sync::Arc::new(b.clone()));
    };
    let body = |sym: &str| format!("plot(request.security(\"{sym}\", \"60\", time(\"240\")))");
    for (chart, kind, sym) in [
        ("BINANCE:BTCUSDT", "crypto", "FX:EURUSD"),
        ("BINANCE:BTCUSDT", "crypto", "COMEX:GC1!"),
        ("FX:EURUSD", "forex", "COMEX:GC1!"),
    ] {
        let e = env(chart, kind);
        feed(&e, sym);
        let (via, _) = run_fed(&body(sym), &b, e);
        let own_kind = if sym.starts_with("FX:") { "forex" } else { "futures" };
        let (own, _) = run_fed("plot(time(\"240\"))", &b, env(sym, own_kind));
        assert_eq!(via, own, "{sym} from a {chart} chart");
    }
}

/// In a replay, another symbol's bars stop at its moment: a feed has them
/// finished, and lookahead (or the forming bar) would show how they end.
#[test]
fn feeds_stop_at_a_replays_moment() {
    let b = bars(48);
    let h4 = Timeframe::parse("4h").unwrap();
    let fours: Vec<Bar> = b
        .chunks(4)
        .map(|c| Bar {
            close: c[3].close,
            ..c[0]
        })
        .collect();
    let e = Env::default();
    e.feeds.write().unwrap().insert(
        crate::feed_key("BINANCE:ETHUSDT", h4),
        std::sync::Arc::new(fours.clone()),
    );
    let run = |now: Option<i64>, forming: bool| {
        let src = "//@version=6\nindicator(\"T\")\nplot(request.security(\"BINANCE:ETHUSDT\", \"240\", close, lookahead = barmerge.lookahead_on))";
        let s = compile(src, "t.pine", e.clone()).unwrap();
        let mut inst = Instance::with_factory(s.meta(), &s.meta().default_inputs(), s.factory());
        inst.set_about(opentern_series::study::About {
            now,
            replay: now.is_some(),
            ..Default::default()
        });
        // Two hours into the sixth one.
        inst.recompute_with_last(&b[..22], &[false; 22], H1, forming);
        inst.out.plots[0][21]
    };
    assert_eq!(run(None, false), fours[5].close, "the feed has it finished");
    let now = Some(b[22].time);
    assert_eq!(run(now, false), fours[4].close);
    assert_eq!(run(now, true), fours[4].close);
}

/// Ways of writing things that real scripts use.
#[test]
fn loose_syntax() {
    let last = |src: &str| -> f64 {
        let s = compile(src, "t.pine", Env::default()).unwrap_or_else(|e| panic!("{src}: {e}"));
        let mut st = s.study(&Inputs::default());
        let out = st.run(&bars(60), H1);
        assert!(st.error().is_none(), "{src}: {:?}", st.error());
        *out.plots[0].last().unwrap()
    };
    // A loop variable's type, in both kinds of loop.
    let v6 = "//@version=6\nindicator(\"T\")\n";
    assert_eq!(
        last(&format!("{v6}n = 0\nfor int i = 1 to 3\n    n += i\nplot(n)")),
        6.0
    );
    let over = "n = 0.0\nfor float x in array.from(1.5, 2.5)\n    n += x\nplot(n)";
    assert_eq!(last(&format!("{v6}{over}")), 4.0);
    // Triple quotes hold line breaks and other quotes; `//` isn't a comment
    // in them.
    for q in ["\"\"\"", "'''"] {
        let src = format!("{v6}s = {q}it's \"a\"\n  // b{q} + \"c\" // d\nplot(str.length(s))");
        assert_eq!(last(&src), 16.0, "{src}");
    }
    assert!(compile(&format!("{v6}s = '''a\nplot(1)"), "t.pine", Env::default()).is_err());
    // A comma at the end of a line joins nothing.
    let v4 = "//@version=4\nstudy(\"T\")\n";
    let src = "var a = array.new_float(0)\nif barstate.isfirst\n    array.push(a, 1),array.push(a, 2),\nn = array.size(a)\nplot(n)";
    assert_eq!(last(&format!("{v4}{src}")), 2.0);
    // Before version 6 an argument could come twice: the first counts.
    let twice =
        |v: u8| format!("//@version={v}\nindicator(\"T\", linktoseries = true)\nplot(5, title = \"a\", title = \"b\")");
    assert_eq!(last(&twice(5)), 5.0);
    assert!(compile(&twice(6), "t.pine", Env::default()).is_err());
    let src = "//@version=5\nindicator(\"T\", title = \"U\")\nn = input.int(7, title = \"N\", defval = 9)\nplot(n)";
    assert_eq!(last(src), 7.0);
    // `//@version = 4`, and `transp` on plotarrow().
    let src = "// (c) someone\n//@version = 4\nstudy(\"T\")\nplotarrow(round(2.4), transp = 40)";
    assert_eq!(last(src), 2.0);
    // A number as a direction.
    let src = "//@version=4\nstrategy(\"T\")\nif bar_index == 5\n    strategy.entry(\"S\", 0, 2)\nplot(strategy.position_size)";
    assert_eq!(last(src), -2.0);
}

/// `request.footprint`: the rows, what's read off them, as functions and
/// methods, on the chart's bars and through `request.security`.
#[test]
fn footprints_read_as_on_tradingview() {
    use crate::{NoPrints, PrintKey, PrintSet};
    use opentern_core::footprint::{Footprint, Row};
    use std::sync::Arc;
    let b = bars(8);
    let env = Env::default();
    let tick = env.mintick;
    let row = |at, buy, sell| Row { at, buy, sell };
    // Rows of 10 ticks from price 99.8 (at 0.01); the second is empty.
    let k = (99.8 / (tick * 10.0)).round() as i64;
    let f = Arc::new(Footprint {
        rows: vec![row(k, 1.0, 5.0), row(k + 2, 16.0, 2.0), row(k + 3, 4.0, 4.0)],
    });
    let give = |tf: Timeframe, none| {
        let env = env.clone();
        let key = PrintKey {
            symbol: env.tickerid.clone(),
            tf,
            ticks: 10,
        };
        let bars = b
            .iter()
            .skip(4)
            .map(|b| {
                (
                    if tf == H1 {
                        b.time
                    } else {
                        b.time.div_euclid(14_400_000) * 14_400_000
                    },
                    f.clone(),
                )
            })
            .collect();
        let set = PrintSet {
            bars: Arc::new(bars),
            none,
            tick,
        };
        Env {
            prints: Arc::new(std::sync::RwLock::new([(key, set)].into())),
            ..env
        }
    };
    let last = |body: &str| {
        let src = format!("footprint f = request.footprint(10)\nplot({body})");
        *run_fed(&src, &b, give(H1, None)).0.last().unwrap()
    };
    for (body, want) in [
        ("na(f) ? na : f.buy_volume()", 21.0),
        ("na(f) ? na : footprint.sell_volume(f)", 11.0),
        ("na(f) ? na : f.total_volume()", 32.0),
        ("na(f) ? na : f.delta()", 10.0),
        ("na(f) ? na : f.rows().size()", 4.0),
        ("na(f) ? na : f.rows().get(1).total_volume()", 0.0),
        ("na(f) ? na : f.poc().down_price()", 100.0),
        ("na(f) ? na : f.poc().up_price()", 100.1),
        ("na(f) ? na : f.vah().up_price()", 100.2),
        ("na(f) ? na : f.val().down_price()", 100.0),
        ("na(f) ? na : f.get_row_by_price(100.05).delta()", 14.0),
        ("na(f) ? na : f.get_row_by_price(100.1).buy_volume()", 4.0),
        ("na(f) ? na : na(f.get_row_by_price(300)) ? 1 : 0", 1.0),
        ("na(f) ? na : f.poc().has_buy_imbalance() ? 1 : 0", 1.0),
        ("na(f) ? na : f.rows().last().has_sell_imbalance() ? 1 : 0", 0.0),
    ] {
        let got = last(body);
        assert!((got - want).abs() < 1e-9, "{body}: {got}, not {want}");
    }
    // Looping over the rows, with their type written out.
    let src = "f = request.footprint(10)\nfloat sum = 0\nif not na(f)\n    array<volume_row> rows = f.rows()\n    \
               for r in rows\n        sum += r.buy_volume()\nplot(sum)";
    let p = run_fed(src, &b, give(H1, None)).0;
    assert_eq!((p[0], p[7]), (0.0, 21.0));
    // The bar before's, and a longer interval's.
    let src = "f = request.footprint(10)[1]\nplot(na(f) ? -1 : f.delta())";
    let p = run_fed(src, &b, give(H1, None)).0;
    assert_eq!((p[4], p[5]), (-1.0, 10.0));
    let h4 = Timeframe::parse("4h").unwrap();
    let src = "f = request.security(syminfo.tickerid, \"240\", request.footprint(10))\nplot(na(f) ? -1 : f.delta())";
    assert_eq!(*run_fed(src, &b, give(h4, None)).0.last().unwrap(), 10.0);

    // Nothing there: na, and what's said when it's read anyway.
    let says = |env: Env| {
        let src = "//@version=6\nindicator(\"T\")\nf = request.footprint(10)\nplot(f.delta())";
        let s = compile(src, "t.pine", env).unwrap();
        let mut st = s.study(&Inputs::default());
        st.run(&b, H1);
        assert_eq!(st.prints()[0].key.ticks, 10);
        st.error().unwrap().to_string()
    };
    assert!(says(env.clone()).contains("still loading"));
    let none = says(give(h4, None));
    assert!(none.contains("still loading"), "{none}");
    let none = says(give(H1, Some(NoPrints::Unsupported)));
    assert!(none.contains("isn't available for this symbol"), "{none}");
    let none = says(give(H1, None));
    assert!(none.contains("check it with na()"), "{none}");
    let na = run_fed("f = request.footprint(10)\nplot(na(f) ? 1 : 0)", &b, env.clone()).0;
    assert!(na.iter().all(|v| *v == 1.0));
}

/// What common slips say, and the line they point at.
#[test]
fn mistakes_are_named() {
    for (body, line, says) in [
        ("plot(close, \"A)\nplot(open)", 3, "This string isn't closed."),
        (
            "f(x)\n    x + 1\nplot(f(close))",
            4,
            "This line is indented, but nothing above it starts a block (a function needs '=>' after its brackets).",
        ),
        ("f(x) =\n    x + 1\nplot(f(close))", 3, "Unexpected '=' here."),
        (
            "if close > open\nx = 1\nplot(close)",
            3,
            "The 'if' has nothing under it: indent its lines by 4 spaces.",
        ),
        (
            "if close > open\n  x = 1\nplot(close)",
            3,
            "Put the 'if' body on the following lines, indented.",
        ),
        (
            "x = 1\n    y = 2\nplot(x)",
            4,
            "This line is indented more than it should be.",
        ),
        (
            "plot(ta.smaa(close, 10))",
            3,
            "Unknown function \"ta.smaa\". Did you mean ta.sma()?",
        ),
        (
            "plot(at.sma(close, 10))",
            3,
            "Unknown function \"at.sma\". Did you mean ta.sma()?",
        ),
        (
            "length = 10\nplot(ta.sma(close, lenght))",
            4,
            "Unknown name \"lenght\". Did you mean length?",
        ),
        ("plot(Close)", 3, "Unknown name \"Close\". Did you mean close?"),
        ("x = close +\nplot(x)", 3, "Something's missing after '+'."),
        ("x = close * / open\nplot(x)", 3, "Unexpected '/'."),
        ("plot(close))", 3, "Unexpected ')' here."),
        ("plot(close[1]])", 3, "Expected ',' or ')'."),
        ("plot(close[1)\nplot(open)", 3, "Missing ']'."),
        (
            "if close = open\n    x = 1\nplot(close)",
            3,
            "Use '==' to compare; '=' gives a name its value.",
        ),
        (
            "x := 1\nplot(x)",
            3,
            "\"x\" isn't declared yet. Declare it with \"=\" first.",
        ),
        (
            "x = 1\nx = 2\nplot(x)",
            4,
            "\"x\" is already declared. Use := to change its value.",
        ),
        ("plot(ta.sma(close))", 3, "ta.sma() needs a value for \"length\"."),
        ("plot(ta.sma(close, 10, 3))", 3, "Too many arguments for ta.sma()."),
        (
            "plot(close, colour = color.red)",
            3,
            "plot() has no argument called \"colour\".",
        ),
        (
            "plot(ta.sma(close, \"10\"))",
            3,
            "ta.sma() takes numbers, and \"10\" is text.",
        ),
        (
            "x = \"a\" + 1\nplot(close)",
            3,
            "Text and a number can't be joined: turn the number into text with str.tostring(x).",
        ),
        (
            "else\n    x = 1\nplot(close)",
            3,
            "This 'else' has no 'if' above it at the same indentation.",
        ),
        (
            "if close > open:\n    x = 1\nplot(close)",
            3,
            "Pine needs no ':' after an 'if': take it out.",
        ),
        (
            "x = close > open && close > 1\nplot(x ? 1 : 0)",
            3,
            "Pine uses 'and' instead of '&&'.",
        ),
        (
            "x = close > open || close > 1\nplot(x ? 1 : 0)",
            3,
            "Pine uses 'or' instead of '||'.",
        ),
        ("f(x) ==> x\nplot(f(1))", 3, "Unexpected '>'."),
        ("x = close > open ? 1\nplot(x)", 3, "Expected ':'."),
        ("x = close > open 1 : 2\nplot(x)", 3, "Unexpected 1 here."),
        ("x = 1;\nplot(x)", 3, "Pine lines don't end with ';': take it out."),
        ("for i = 0 10\n    x = i\nplot(close)", 3, "Expected 'to'."),
        (
            "if close > open {\n    x = 1\n}\nplot(close)",
            3,
            "Pine has no braces: put the 'if' body on the following lines, indented.",
        ),
        (
            "def f(x) =>\n    x\nplot(f(1))",
            3,
            "A function is written without a word before it: name(x) => …",
        ),
        ("var x = 0\nx++\nplot(x)", 4, "Pine has no '++': write x += 1."),
        ("plot(close \"A\")", 3, "Expected ',' or ')'."),
        ("plot(close,, \"A\")", 3, "Unexpected ','."),
        (
            "if close > open\n    plot(close)",
            4,
            "plot() can't be used in a local block or function (Pine's rule).",
        ),
        ("x = !true\nplot(close)", 3, "Pine uses 'not' instead of '!'."),
        (
            "if close\n    x = 1\nplot(close)",
            3,
            "This needs true or false, not a number. Compare it with something, like x > 0.",
        ),
        (
            "study(\"a\")\nplot(close)",
            3,
            "A script can only declare indicator(), strategy() or library() once.",
        ),
        (
            "plot(close, color = color.rainbow)",
            3,
            "Unknown name \"color.rainbow\".",
        ),
        (
            "plot(close, color = #GG0000)",
            3,
            "\"#GG0000\" isn't a colour (use #RRGGBB or #RRGGBBAA).",
        ),
        (
            "plot(sma(close, 10))",
            3,
            "Unknown function \"sma\". Did you mean ta.sma()?",
        ),
        (
            "x = switch\n    close > open : 1\n    => 2\nplot(x)",
            4,
            "Expected '=>'.",
        ),
        ("plot(close, “A”)", 3, "Use a straight quote (\" or ') instead of “."),
        (
            "if close > open\nplot(close)",
            3,
            "The 'if' has nothing under it: indent its lines by 4 spaces.",
        ),
        ("while\n    x = 1\nplot(close)", 3, "The line ends too early."),
        ("x = input.int(10 \"Length\")\nplot(x)", 3, "Expected ',' or ')'."),
        ("x = close.foo\nplot(x)", 3, "Unknown name \"close.foo\"."),
        ("x = close.foo()\nplot(x)", 3, "Unknown function \"close.foo\"."),
        (
            "import foo\nplot(close)",
            3,
            "There's no library called \"foo\" in your scripts. Add a script that starts with library(\"foo\").",
        ),
        ("2x = 1\nplot(close)", 3, "A name can't start with a digit: \"2x\"."),
        (
            "if = 1\nplot(close)",
            3,
            "\"if\" is a word of Pine's own and can't be a name.",
        ),
        (
            "[a, b] = ta.macd(close, 12, 26, 9)\nplot(a)",
            3,
            "There are 2 names on the left, but 3 values on the right.",
        ),
        ("(a, b) = ta.macd(close, 12, 26, 9)\nplot(a)", 3, "Expected ')'."),
        ("float x\nplot(x)", 3, "Give \"x\" a value, for example x = na."),
        (
            "int x = \"a\"\nplot(x)",
            3,
            "\"x\" is declared as int, but its value is text.",
        ),
        (
            "plot(ta.sma(close, -1))",
            3,
            "The length must be greater than 0 (got -1).",
        ),
        (
            "f(x) =>\n    return x\nplot(f(1))",
            4,
            "Pine has no 'return': a function gives back its last line.",
        ),
        ("# hello\nplot(close)", 3, "A comment starts with //, not #."),
    ] {
        let e = err(body);
        assert_eq!((e.line, e.message.as_str()), (line, says), "{body}");
    }
    // Wrapped lines and blocks that are fine stay fine.
    for body in [
        "x = close +\n  open\nplot(x)",
        "x = ta.sma(close,\n10)\nplot(x)",
        "x = (close +\nopen)\nplot(x)",
        "x = 1\nif close > open\n    x := 2\nelse\n    // nothing yet\n    x := 3\nplot(x)",
        "f(x) =>\n    y = x\n    y\ng(x) =>\n    y = x\n    y\nplot(f(1) + g(2))",
        "[a, b, _] = ta.macd(close, 12, 26, 9)\nplot(a - b)",
        "x = close > open ? \"up\" + \"!\" : \"down\"\nplot(close)",
        "bool up = na(close[1])\nplot(up ? 1 : 0)",
        "p = ta.pivot_point_levels(\"Traditional\", timeframe.change(\"1D\"))\nplot(p.get(0))",
    ] {
        run(body, 30);
    }
}

/// Looking ahead runs the month under way again on every day of it: what
/// that adds to an array, a map or an object mustn't stay.
#[test]
fn looking_ahead_leaves_collections_alone() {
    let src = r#"//@version=6
indicator("T")
type Box
    array<float> held
kept() =>
    var a = array.new<float>()
    var m = map.new<int, int>()
    var b = Box.new(array.new<float>())
    a.push(close)
    m.put(m.size(), 1)
    b.held.push(close)
    [a, m, b.held.size(), bar_index]
[a, m, n, i] = request.security(syminfo.tickerid, "1M", kept(), lookahead = barmerge.lookahead_on)
plot(a.size())
plot(m.size())
plot(n)
plot(i + 1)
plot(a.last() - close)
"#;
    let p = {
        let s = compile(src, "t.pine", Env::default()).unwrap();
        s.study(&Inputs::default())
            .run(
                &daily(jiff::civil::date(2024, 2, 1), 200),
                Timeframe::parse("1D").unwrap(),
            )
            .plots
    };
    let last = p[3].iter().rev().find(|v| v.is_finite()).copied().unwrap();
    assert!(last > 5.0, "{last}");
    for day in 0..200 {
        for k in 0..3 {
            assert_eq!(p[k][day].to_bits(), p[3][day].to_bits(), "plot {k}, day {day}");
        }
        assert!(p[4][day].abs() < 1e-9, "day {day}");
    }
}

/// Issue #161: a longer interval of the chart's own symbol reaches back
/// past the chart's first bar. Eight weeks of 4h bars, with a year of weekly ones
/// in the feed: a 20-week average is there from the first bar, and right.
#[test]
fn a_longer_interval_reaches_back_before_the_chart() {
    const HOUR: i64 = 3_600_000;
    let (h4, w1) = (Timeframe::new(4, Unit::Hour), Timeframe::new(1, Unit::Week));
    let monday = "2024-01-01T00:00:00Z"
        .parse::<jiff::Timestamp>()
        .unwrap()
        .as_millisecond();
    // 60 weeks of 4h bars; the chart has them from a Thursday in week 52.
    let every: Vec<Bar> = (0..60 * 42)
        .map(|i| {
            let c = 100.0 + (i as f64 * 0.11).sin() * 30.0 + i as f64 * 0.02;
            Bar {
                time: monday + i * 4 * HOUR,
                open: c - 0.5,
                high: c + 2.0 + (i % 7) as f64,
                low: c - 2.0 - (i % 5) as f64,
                close: c,
                quote_volume: None,
                volume: 10.0 + (i % 11) as f64,
            }
        })
        .collect();
    let weeks: Vec<Bar> = every
        .chunks(42)
        .map(|w| Bar {
            time: w[0].time,
            open: w[0].open,
            high: w.iter().map(|b| b.high).fold(f64::MIN, f64::max),
            low: w.iter().map(|b| b.low).fold(f64::MAX, f64::min),
            close: w[41].close,
            quote_volume: None,
            volume: w.iter().map(|b| b.volume).sum(),
        })
        .collect();
    let from = 52 * 42 + 20;
    let chart = &every[from..];
    let env = Env {
        tickerid: "BINANCE:BTCUSDT".into(),
        ..Env::default()
    };
    let run = |expr: &str, kind: opentern_series::study::ChartKind| {
        let src = format!("//@version=6\nindicator(\"T\")\nplot(request.security(syminfo.tickerid, \"1W\", {expr}))");
        let s = compile(&src, "t.pine", env.clone()).unwrap_or_else(|e| panic!("{e}\n{src}"));
        let mut inst = Instance::with_factory(s.meta(), &s.meta().default_inputs(), s.factory());
        inst.set_about(opentern_series::study::About {
            kind,
            ..Default::default()
        });
        inst.recompute_with_last(chart, &vec![false; chart.len()], h4, false);
        let older = inst
            .latest_state()
            .and_then(|a| a.downcast_ref::<crate::PineStudy>())
            .map(|p| (p.older().to_vec(), p.wanted().to_vec()));
        (inst.out.plots.remove(0), older.unwrap())
    };
    let standard = opentern_series::study::ChartKind::Standard;
    let sma = |k: usize| weeks[k + 1 - 20..=k].iter().map(|b| b.close).sum::<f64>() / 20.0;

    // Without the feed: as far as the chart's own bars go, and it says which
    // bars would help. The script doesn't wait for them.
    let (p, (older, wanted)) = run("ta.sma(close, 20)", standard);
    assert!(p.iter().all(|v| v.is_nan()));
    assert_eq!(older, [crate::Want::plain("BINANCE:BTCUSDT", w1)]);
    assert!(wanted.is_empty());

    env.feeds.write().unwrap().insert(
        crate::feed_key("BINANCE:BTCUSDT", w1),
        std::sync::Arc::new(weeks.clone()),
    );
    // Finished weeks only: the last one's average, the week that ends on
    // this bar included.
    let (p, _) = run("ta.sma(close, 20)", standard);
    for (i, v) in p.iter().enumerate() {
        let done = (from + i + 1) / 42 - 1;
        assert!((v - sma(done)).abs() < 1e-9, "bar {i}: {v} {}", sma(done));
    }
    // As the report has it, with lookahead: the week so far counts.
    let (p, _) = run("ta.sma(close, 20), lookahead = barmerge.lookahead_on", standard);
    for (i, v) in p.iter().enumerate() {
        let k = (from + i) / 42;
        let want = sma(k) + (chart[i].close - weeks[k].close) / 20.0;
        assert!((v - want).abs() < 1e-9, "bar {i}: {v} {want}");
    }
    // The week the chart starts in is whole once it's over, and its high
    // and low aren't known before.
    for (f, of) in [
        ("open", Box::new(|b: &Bar| b.open) as Box<dyn Fn(&Bar) -> f64>),
        ("high", Box::new(|b: &Bar| b.high)),
        ("low", Box::new(|b: &Bar| b.low)),
        ("volume", Box::new(|b: &Bar| b.volume)),
    ] {
        let (p, _) = run(f, standard);
        for (i, v) in p.iter().enumerate() {
            let done = (from + i + 1) / 42 - 1;
            assert!((v - of(&weeks[done])).abs() < 1e-9, "{f}, bar {i}: {v}");
        }
    }
    let (p, _) = run("high, lookahead = barmerge.lookahead_on", standard);
    assert_eq!(p[0], chart[0].high.max(weeks[52].open), "nothing from later that week");
    // Other kinds of bars aren't continued with the symbol's own.
    let (p, (older, _)) = run("ta.sma(close, 20)", opentern_series::study::ChartKind::HeikinAshi);
    assert!(p.iter().all(|v| v.is_nan()) && older.is_empty());
    // Nor are bars that don't line up.
    let off: Vec<Bar> = weeks
        .iter()
        .map(|b| Bar {
            time: b.time - 86_400_000,
            ..*b
        })
        .collect();
    env.feeds
        .write()
        .unwrap()
        .insert(crate::feed_key("BINANCE:BTCUSDT", w1), std::sync::Arc::new(off));
    assert!(run("ta.sma(close, 20)", standard).0.iter().all(|v| v.is_nan()));
}
