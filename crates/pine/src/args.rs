//! Matching a call's arguments to its parameters. One set of rules for every
//! call: the compiler's (functions, built-ins, constructors) and a method's,
//! whose parameters are only known once the receiver picks it at run time.

thread_local! {
    static REPEATS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// While it lives, a parameter given twice keeps the first value: Pine before
/// version 6 took that, and published scripts do it.
pub(crate) struct Repeats(bool);

impl Repeats {
    pub(crate) fn allow(yes: bool) -> Repeats {
        Repeats(REPEATS.replace(yes))
    }
}

/// Sets the rule for what's compiled next (the compiler, as it moves between
/// the script and its libraries); `Repeats` puts the old one back.
pub(crate) fn set_repeats(yes: bool) {
    REPEATS.set(yes);
}

impl Drop for Repeats {
    fn drop(&mut self) {
        REPEATS.set(self.0);
    }
}

/// Positional arguments fill the parameters in order, named ones go to their
/// own. Too many arguments, a name there's no parameter for, or a parameter
/// given twice (but see `Repeats`) is an error, as on TradingView. Arguments that only matter on
/// TradingView's servers (`IGNORED_ARGS`) are dropped.
pub(crate) fn bind<'n, T>(
    fname: &str,
    params: &[&str],
    args: impl IntoIterator<Item = (Option<&'n str>, T)>,
) -> Result<Vec<Option<T>>, String> {
    let mut out: Vec<Option<T>> = (0..params.len()).map(|_| None).collect();
    let mut pos = 0;
    for (name, v) in args {
        let k = match name {
            None => {
                pos += 1;
                if pos > params.len() {
                    return Err(format!("Too many arguments for {fname}()."));
                }
                pos - 1
            }
            Some(n) => match params.iter().position(|p| *p == n) {
                Some(k) => k,
                None if crate::compile::IGNORED_ARGS.contains(&n) => continue,
                None => return Err(format!("{fname}() has no argument called \"{n}\".")),
            },
        };
        if out[k].is_some() {
            if REPEATS.get() {
                continue;
            }
            return Err(format!("{fname}() has \"{}\" twice.", params[k]));
        }
        out[k] = Some(v);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::bind;

    const P: &[&str] = &["a", "b", "c"];

    fn run(args: &[(Option<&'static str>, i32)]) -> Result<Vec<Option<i32>>, String> {
        bind("f", P, args.iter().copied())
    }

    #[test]
    fn positional_then_named() {
        assert_eq!(run(&[(None, 1), (Some("c"), 3)]), Ok(vec![Some(1), None, Some(3)]));
        // A positional one after a named one takes the next free position.
        assert_eq!(run(&[(Some("c"), 3), (None, 1)]), Ok(vec![Some(1), None, Some(3)]));
        assert_eq!(run(&[(None, 1), (Some("editable"), 9)]), Ok(vec![Some(1), None, None]));
    }

    #[test]
    fn mistakes_are_errors() {
        let e = |a: &[(Option<&'static str>, i32)]| run(a).unwrap_err();
        assert_eq!(e(&[(None, 1), (Some("a"), 2)]), "f() has \"a\" twice.");
        assert_eq!(e(&[(Some("b"), 1), (Some("b"), 2)]), "f() has \"b\" twice.");
        assert_eq!(e(&[(Some("z"), 1)]), "f() has no argument called \"z\".");
        assert_eq!(
            e(&[(None, 1), (None, 2), (None, 3), (None, 4)]),
            "Too many arguments for f()."
        );
    }
}
