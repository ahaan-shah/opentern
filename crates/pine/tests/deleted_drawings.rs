//! A drawing that was deleted, or pushed out by `max_lines_count`, takes
//! method calls as Pine does: they do nothing (`l.set_xy1(..)` on it is
//! as quiet as `line.set_xy1(l, ..)`).

use opentern_core::{Bar, Timeframe, Unit};
use opentern_pine::{Env, compile};
use opentern_series::study::Inputs;

#[test]
fn methods_on_deleted_drawings_do_nothing() {
    let script = compile(
        r#"//@version=6
indicator("Deleted drawings", overlay = true, max_lines_count = 2)
var first = line.new(0, 1.0, 1, 1.0)
var gone = line.new(0, 2.0, 1, 2.0)
if bar_index == 1
    gone.delete()
if bar_index == 2
    line.new(0, 3.0, 1, 3.0)
    line.new(0, 4.0, 1, 4.0)
p = chart.point.from_index(bar_index, close)
first.set_first_point(p)
gone.set_first_point(p)
gone.set_xy2(bar_index, close)
label.new(bar_index, close).delete()
"#,
        "deleted.pine",
        Env::default(),
    )
    .unwrap();
    let bars: Vec<Bar> = (0..5)
        .map(|i| Bar {
            time: i * 86_400_000,
            open: 10.0,
            high: 11.0,
            low: 9.0,
            close: 10.0 + i as f64,
            quote_volume: None,
            volume: 1.0,
        })
        .collect();
    let mut run = script.study(&Inputs::default());
    run.run(&bars, Timeframe::new(1, Unit::Day));
    assert!(run.error().is_none(), "{:?}", run.error());
    // `first` was pushed out by the two new lines on bar 2; they stay.
    let ys: Vec<f64> = run.drawings().lines.iter().map(|l| l.y1).collect();
    assert_eq!(ys, [3.0, 4.0]);
}
