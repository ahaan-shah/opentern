//! Parses logical lines into statements. Blocks are lines indented one
//! level deeper than the line that opens them.

use crate::ast::*;
use crate::lexer::{Line, Tok};
use crate::{At, Error};

/// How deep expressions and blocks may nest. Deeper is an error, not a
/// crash: the parser recurses, and a mangled or hostile script
/// (`((((…` a few thousand deep) would overflow the stack, which aborts.
const MAX_DEPTH: usize = 512;

thread_local! {
    static DEPTH: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// One level of nesting, given back when dropped.
struct Deeper;

impl Deeper {
    fn enter(line: usize) -> Result<Deeper, Error> {
        let d = DEPTH.with(|d| {
            d.set(d.get() + 1);
            d.get()
        });
        let guard = Deeper;
        if d > MAX_DEPTH {
            return Err(Error::at(line, "This is nested too deeply."));
        }
        Ok(guard)
    }
}

impl Drop for Deeper {
    fn drop(&mut self) {
        DEPTH.with(|d| d.set(d.get().saturating_sub(1)));
    }
}

struct Cursor<'a> {
    toks: &'a [Tok],
    at: &'a [At],
    pos: usize,
    line: usize,
}

impl<'a> Cursor<'a> {
    fn on(line: &'a Line, pos: usize) -> Cursor<'a> {
        Cursor {
            toks: &line.toks,
            at: &line.at,
            pos,
            line: line.line,
        }
    }

    /// Where token `k` is, or the last one past the end.
    fn place(&self, k: usize) -> At {
        let at = self.at.get(k).or(self.at.last()).copied();
        at.unwrap_or(At {
            line: self.line,
            col: 0,
        })
    }

    fn peek(&self) -> Option<&'a Tok> {
        self.toks.get(self.pos)
    }

    fn peek_at(&self, k: usize) -> Option<&'a Tok> {
        self.toks.get(self.pos + k)
    }

    fn next(&mut self) -> Option<&'a Tok> {
        let t = self.toks.get(self.pos);
        self.pos += 1;
        t
    }

    fn done(&self) -> bool {
        self.pos >= self.toks.len()
    }

    fn eat_op(&mut self, op: &str) -> bool {
        if matches!(self.peek(), Some(Tok::Op(o)) if *o == op) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn eat_word(&mut self, w: &str) -> bool {
        if matches!(self.peek(), Some(Tok::Ident(x)) if x == w) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn expect_op(&mut self, op: &str) -> Result<(), Error> {
        if self.eat_op(op) {
            Ok(())
        } else {
            Err(self.err(format!("Expected '{op}'.")))
        }
    }

    /// An error at the token that comes next.
    fn err(&self, msg: impl Into<String>) -> Error {
        Error::on(self.place(self.pos), msg)
    }

    /// An error at the token just taken.
    fn err_back(&self, msg: impl Into<String>) -> Error {
        Error::on(self.place(self.pos.saturating_sub(1)), msg)
    }

    fn ident(&mut self, what: &str) -> Result<String, Error> {
        match self.next() {
            Some(Tok::Ident(n)) => Ok(n.clone()),
            _ => Err(self.err_back(format!("Expected {what}."))),
        }
    }
}

pub struct Parser {
    lines: Vec<Line>,
    i: usize,
}

const QUALIFIERS: [&str; 3] = ["series", "simple", "const"];
/// Words that can't be a type or a variable name.
const KEYWORDS: [&str; 18] = [
    "and", "or", "not", "if", "else", "for", "to", "by", "in", "while", "switch", "var", "varip", "method", "type",
    "export", "import", "true",
];

/// Keywords Pine also lets variables and parameters be called, as in
/// `string type` (they're only keywords at the start of a statement).
const SOFT: [&str; 6] = ["type", "method", "export", "import", "to", "by"];
const ASSIGN: [&str; 6] = [":=", "+=", "-=", "*=", "/=", "%="];

fn is_name(t: Option<&Tok>) -> bool {
    matches!(t, Some(Tok::Ident(w)) if !KEYWORDS.contains(&w.as_str()) && w != "false")
}

/// A name that can follow a type.
fn is_var_name(t: Option<&Tok>) -> bool {
    is_name(t) || matches!(t, Some(Tok::Ident(w)) if SOFT.contains(&w.as_str()))
}

/// Splits at top-level commas (not those in brackets or type arguments).
fn split_commas(toks: &[Tok], at: &[At]) -> Vec<(Vec<Tok>, Vec<At>)> {
    let mut depth = 0i32;
    let mut parts: Vec<(Vec<Tok>, Vec<At>)> = vec![Default::default()];
    for (k, t) in toks.iter().enumerate() {
        let generic_open = *t == Tok::Op("<")
            && k > 0
            && matches!(&toks[k - 1], Tok::Ident(w) if matches!(w.as_str(), "new" | "array" | "map" | "matrix"));
        match t {
            Tok::Op("(" | "[") => depth += 1,
            Tok::Op(")" | "]") => depth -= 1,
            Tok::Op("<") if generic_open => depth += 1,
            Tok::Op(">") if depth > 0 && generic_depth(&parts) > 0 => depth -= 1,
            _ => {}
        }
        if depth == 0 && *t == Tok::Op(",") {
            parts.push(Default::default());
        } else if let Some(p) = parts.last_mut() {
            p.0.push(t.clone());
            p.1.push(at[k]);
        }
    }
    parts.retain(|p| !p.0.is_empty());
    parts
}

/// Tries to read a type annotation that's followed by a name:
/// `float x`, `series int n`, `array<float> a`, `map<string, int> m`,
/// `float[] a`, `Point p`. Leaves the cursor on the name, or restores it.
fn try_type(c: &mut Cursor) -> Option<String> {
    let save = c.pos;
    while matches!(c.peek(), Some(Tok::Ident(w)) if QUALIFIERS.contains(&w.as_str())) && is_name(c.peek_at(1)) {
        c.pos += 1;
    }
    if !is_name(c.peek()) {
        c.pos = save;
        return None;
    }
    let Some(Tok::Ident(t)) = c.next() else {
        c.pos = save;
        return None;
    };
    let mut ty = t.clone();
    // Dotted types (library.Type).
    while matches!(c.peek(), Some(Tok::Op("."))) && is_name(c.peek_at(1)) {
        c.pos += 1;
        if let Some(Tok::Ident(p)) = c.next() {
            ty.push('.');
            ty.push_str(p);
        }
    }
    if matches!(t.as_str(), "array" | "map" | "matrix") && c.eat_op("<") {
        let mut depth = 1;
        ty.push('<');
        while depth > 0 {
            match c.next() {
                Some(Tok::Op("<")) => {
                    depth += 1;
                    ty.push('<');
                }
                Some(Tok::Op(">")) => {
                    depth -= 1;
                    ty.push('>');
                }
                Some(Tok::Ident(w)) => ty.push_str(w),
                Some(Tok::Op(",")) => ty.push(','),
                Some(Tok::Op(".")) => ty.push('.'),
                _ => {
                    c.pos = save;
                    return None;
                }
            }
        }
    } else if matches!(c.peek(), Some(Tok::Op("["))) && matches!(c.peek_at(1), Some(Tok::Op("]"))) {
        c.pos += 2;
        ty = format!("array<{ty}>");
    }
    if is_var_name(c.peek()) {
        Some(ty)
    } else {
        c.pos = save;
        None
    }
}

impl Parser {
    pub fn new(lines: Vec<Line>) -> Parser {
        // `a = 1, b = 2` declares two variables: split at top-level commas.
        let mut out = Vec::with_capacity(lines.len());
        for l in lines {
            // What follows `=>` is that function's or case's body, which
            // splits its own commas.
            let parts = match arrow(&l.toks) {
                Some(_) => vec![(l.toks, l.at)],
                None => split_commas(&l.toks, &l.at),
            };
            for (toks, at) in parts {
                out.push(Line {
                    indent: l.indent,
                    toks,
                    at,
                    line: l.line,
                });
            }
        }
        Parser { lines: out, i: 0 }
    }

    pub fn program(&mut self) -> Result<Block, Error> {
        self.block(0)
    }

    /// Statements at exactly `indent`, until a line indented less.
    fn block(&mut self, indent: usize) -> Result<Block, Error> {
        let line = self.lines.get(self.i).map_or(0, |l| l.line);
        let _deeper = Deeper::enter(line)?;
        let mut out = Vec::new();
        while self.i < self.lines.len() {
            let l = &self.lines[self.i];
            if l.indent < indent {
                break;
            }
            if l.indent > indent {
                // `f(x)` and an indented line: a function without its arrow.
                let call = matches!(out.last(), Some(Stmt::Expr(Expr::Call { callee, args }, _))
                    if !callee.contains('.') && args.iter().all(|a| a.name.is_none() && matches!(a.value, Expr::Name(_))));
                return Err(Error::on(
                    l.at[0],
                    if call {
                        "This line is indented, but nothing above it starts a block (a function needs '=>' after its brackets)."
                    } else {
                        "This line is indented more than it should be."
                    },
                ));
            }
            out.push(self.statement(indent)?);
        }
        Ok(out)
    }

    /// The indented block after the current line, if any.
    fn sub_block(&mut self, indent: usize) -> Result<Block, Error> {
        if self.i < self.lines.len() && self.lines[self.i].indent > indent {
            let inner = self.lines[self.i].indent;
            if inner != indent + 1 {
                return Err(Error::on(
                    self.lines[self.i].at[0],
                    "Indent blocks by 4 spaces (or one tab).",
                ));
            }
            self.block(inner)
        } else {
            Ok(Vec::new())
        }
    }

    /// The block `what` (an `if`, a loop) has to have under it.
    fn body(&mut self, indent: usize, what: &str, line: usize) -> Result<Block, Error> {
        let b = self.sub_block(indent)?;
        if b.is_empty() {
            return Err(Error::at(
                line,
                format!("The '{what}' has nothing under it: indent its lines by 4 spaces."),
            ));
        }
        Ok(b)
    }

    fn statement(&mut self, indent: usize) -> Result<Stmt, Error> {
        let line = self.lines[self.i].clone();
        self.i += 1;
        self.statement_on(&line, indent)
    }

    /// The statements after `=>` on the same line: `f(x) => a = x * 2, a + 1`.
    fn inline_body(&mut self, c: &mut Cursor, indent: usize) -> Result<Block, Error> {
        let (rest, at) = (&c.toks[c.pos..], &c.at[c.pos..]);
        c.pos = c.toks.len();
        split_commas(rest, at)
            .into_iter()
            .map(|(toks, at)| {
                let line = Line {
                    indent,
                    toks,
                    at,
                    line: c.line,
                };
                self.statement_on(&line, indent)
            })
            .collect()
    }

    fn statement_on(&mut self, line: &Line, indent: usize) -> Result<Stmt, Error> {
        let _deeper = Deeper::enter(line.line)?;
        let mut c = Cursor::on(line, 0);
        let ln = line.line;
        if let Some(Tok::Ident(w)) = c.peek() {
            let says = match (w.as_str(), c.peek_at(1)) {
                ("else", _) => "This 'else' has no 'if' above it at the same indentation.",
                ("def" | "function" | "func", Some(Tok::Ident(_))) => {
                    "A function is written without a word before it: name(x) => …"
                }
                ("return", Some(t)) if !matches!(t, Tok::Op("=" | ":=" | "(" | "." | ",")) => {
                    "Pine has no 'return': a function gives back its last line."
                }
                ("if" | "for" | "while" | "and" | "or" | "not" | "true" | "false", Some(Tok::Op("="))) => {
                    return Err(c.err(format!("\"{w}\" is a word of Pine's own and can't be a name.")));
                }
                _ => "",
            };
            if !says.is_empty() {
                return Err(c.err(says));
            }
        }
        // Library exports are ordinary declarations here.
        c.eat_word("export");
        if c.eat_word("import") {
            let mut path = String::new();
            while let Some(t) = c.peek() {
                match t {
                    Tok::Ident(w) if w == "as" => break,
                    Tok::Ident(w) => path.push_str(w),
                    Tok::Int(i) => path.push_str(&i.to_string()),
                    Tok::Op(o) => path.push_str(o),
                    _ => {}
                }
                c.pos += 1;
            }
            let alias = if c.eat_word("as") {
                c.ident("a name after 'as'")?
            } else {
                path.split('/').nth(1).unwrap_or("lib").to_string()
            };
            return Ok(Stmt::Import { path, alias, line: ln });
        }
        if matches!(c.peek(), Some(Tok::Ident(w)) if w == "type") && is_name(c.peek_at(1)) && c.toks.len() - c.pos == 2
        {
            c.pos += 1;
            let name = c.ident("the type's name")?;
            let mut fields = Vec::new();
            for f in self.sub_lines(indent) {
                let mut fc = Cursor::on(&f, 0);
                let varip = fc.eat_word("varip");
                let ty = try_type(&mut fc);
                let fname = fc.ident("a field name")?;
                let default = if fc.eat_op("=") {
                    Some(Self::expr(&mut fc)?)
                } else {
                    None
                };
                if !fc.done() {
                    return Err(fc.err("Expected one field per line: float x or float x = 0."));
                }
                fields.push(TypeField {
                    name: fname,
                    default,
                    ty,
                    varip,
                });
            }
            return Ok(Stmt::Type { name, fields, line: ln });
        }
        if matches!(c.peek(), Some(Tok::Ident(w)) if w == "enum") && is_name(c.peek_at(1)) && c.toks.len() - c.pos == 2
        {
            c.pos += 1;
            let name = c.ident("the enum's name")?;
            let mut members = Vec::new();
            for f in self.sub_lines(indent) {
                let mut fc = Cursor::on(&f, 0);
                let m = fc.ident("a member name")?;
                let title = if fc.eat_op("=") {
                    match fc.peek() {
                        Some(Tok::Str(s)) => {
                            let s = s.to_string();
                            fc.pos += 1;
                            s
                        }
                        _ => return Err(fc.err("An enum member's title must be a string.")),
                    }
                } else {
                    m.clone()
                };
                if !fc.done() {
                    return Err(fc.err("Expected one enum member per line: name or name = \"Title\"."));
                }
                members.push((m, title));
            }
            if members.is_empty() {
                return Err(c.err("An enum needs at least one member."));
            }
            return Ok(Stmt::Enum {
                name,
                members,
                line: ln,
            });
        }
        let method = matches!(c.peek(), Some(Tok::Ident(w)) if w == "method") && is_name(c.peek_at(1));
        if method {
            c.pos += 1;
        }
        // Function definition: name(params) => …
        if let (Some(Tok::Ident(name)), Some(Tok::Op("("))) = (c.peek(), c.peek_at(1))
            && Self::is_func_def(&c.toks[c.pos..])
        {
            let name = name.clone();
            c.pos += 2;
            let mut params = Vec::new();
            while !c.eat_op(")") {
                let simple =
                    matches!(c.peek(), Some(Tok::Ident(w)) if w == "simple" || w == "const") && is_name(c.peek_at(1));
                let ty = try_type(&mut c);
                let p = c.ident("a parameter name")?;
                let default = if c.eat_op("=") { Some(Self::expr(&mut c)?) } else { None };
                params.push((p, default, ty, simple));
                if !c.eat_op(",") && !matches!(c.peek(), Some(Tok::Op(")"))) {
                    return Err(c.err("Expected ',' or ')' in the parameters."));
                }
            }
            c.expect_op("=>")?;
            let body = if c.done() {
                self.sub_block(indent)?
            } else {
                self.inline_body(&mut c, indent)?
            };
            return Ok(Stmt::Func {
                name,
                params,
                body,
                line: ln,
                method,
            });
        }
        if method {
            return Err(c.err("Expected a method definition: method name(Type this, …) =>"));
        }
        if c.eat_word("break") {
            return Ok(Stmt::Break);
        }
        if c.eat_word("continue") {
            return Ok(Stmt::Continue);
        }
        if let Some(l) = self.loop_stmt(&mut c, indent)? {
            return Ok(l);
        }
        // Declarations: [var|varip] [type] name = …, or [a, b] = …
        let save = c.pos;
        // v3 and v4 scripts may call a variable `var` or `switch`.
        let named = matches!(c.peek_at(1), Some(Tok::Op("=" | ":=")));
        let persist = if named {
            Persist::No
        } else if c.eat_word("varip") {
            Persist::Varip
        } else if c.eat_word("var") {
            Persist::Var
        } else {
            Persist::No
        };
        let chart_qualified = matches!(c.peek(), Some(Tok::Ident(q)) if matches!(q.as_str(), "simple" | "series"));
        let ty = try_type(&mut c);
        if ty.is_none() && c.eat_op("[") {
            // [a, b] = … only if the brackets hold plain names.
            let mut names = Vec::new();
            let mut ok = true;
            loop {
                match c.peek() {
                    Some(Tok::Ident(n)) => {
                        names.push(n.clone());
                        c.pos += 1;
                    }
                    _ => {
                        ok = false;
                        break;
                    }
                }
                if c.eat_op("]") {
                    break;
                }
                if !c.eat_op(",") {
                    ok = false;
                    break;
                }
            }
            if ok && c.eat_op("=") {
                let at = c.place(save);
                let value = self.expr_tail(&mut c, indent)?;
                return Ok(Stmt::Decl {
                    persist,
                    names,
                    ty: None,
                    chart_qualified: false,
                    value,
                    line: ln,
                    at,
                });
            }
            if persist != Persist::No {
                return Err(c.err("Expected '=' after the names."));
            }
            // Not a tuple declaration: an expression starting with '['.
            c.pos = save;
        } else {
            // A possibly dotted name followed by an assignment operator.
            let start = c.pos;
            let at = c.place(start);
            let mut name = String::new();
            if let Some(Tok::Ident(n)) = c.peek() {
                name = n.clone();
                c.pos += 1;
                while matches!(c.peek(), Some(Tok::Op("."))) && matches!(c.peek_at(1), Some(Tok::Ident(_))) {
                    c.pos += 1;
                    if let Some(Tok::Ident(p)) = c.next() {
                        name.push('.');
                        name.push_str(p);
                    }
                }
            }
            if !name.is_empty()
                && let Some(Tok::Op(op)) = c.peek()
            {
                match *op {
                    "=" if !name.contains('.') => {
                        c.pos += 1;
                        let value = self.expr_tail(&mut c, indent)?;
                        return Ok(Stmt::Decl {
                            persist,
                            names: vec![name],
                            chart_qualified: chart_qualified && ty.is_some(),
                            ty,
                            value,
                            line: ln,
                            at,
                        });
                    }
                    ":=" | "+=" | "-=" | "*=" | "/=" | "%=" if persist == Persist::No && ty.is_none() => {
                        c.pos += 1;
                        let value = self.expr_tail(&mut c, indent)?;
                        return Ok(Stmt::Assign {
                            name,
                            op,
                            value,
                            line: ln,
                            at,
                        });
                    }
                    _ => {}
                }
            }
            c.pos = start;
        }
        if persist != Persist::No || ty.is_some() {
            let named = is_name(c.toks.get(save)) && is_name(c.toks.get(save + 1)) && c.toks.len() == save + 2;
            return Err(match (named, c.toks.get(save + 1)) {
                (true, Some(Tok::Ident(n))) => c.err(format!("Give \"{n}\" a value, for example {n} = na.")),
                _ => c.err("Expected a name and '=' here."),
            });
        }
        c.pos = save;
        if matches!(c.peek(), Some(Tok::Ident(w)) if w == "if" || w == "switch")
            && !matches!(c.peek_at(1), Some(Tok::Op("=" | ":=" | ".")))
        {
            return Ok(Stmt::Expr(self.expr_tail(&mut c, indent)?, ln));
        }
        let e = Self::expr(&mut c)?;
        // a.get(0).x := value
        if let (Expr::Dot(..), Some(Tok::Op(op))) = (&e, c.peek())
            && ASSIGN.contains(op)
            && let Expr::Dot(obj, field) = e
        {
            c.pos += 1;
            let value = self.expr_tail(&mut c, indent)?;
            return Ok(Stmt::AssignField {
                obj: *obj,
                field,
                op,
                value,
                line: ln,
            });
        }
        if !c.done() {
            return Err(c.err(format!("Unexpected {} here.", describe(c.peek().expect("not done")))));
        }
        Ok(Stmt::Expr(e, ln))
    }

    /// A `for` or `while`, if one starts here.
    fn loop_stmt(&mut self, c: &mut Cursor, indent: usize) -> Result<Option<Stmt>, Error> {
        let ln = c.line;
        if c.eat_word("for") {
            // for [i, x] in arr
            if c.eat_op("[") {
                let i = c.ident("the index variable")?;
                c.expect_op(",")?;
                let v = c.ident("the item variable")?;
                c.expect_op("]")?;
                if !c.eat_word("in") {
                    return Err(c.err("Expected 'in'."));
                }
                let over = Self::expr(c)?;
                let body = self.body(indent, "for", ln)?;
                return Ok(Some(Stmt::ForIn {
                    idx: Some(i),
                    var: v,
                    over,
                    body,
                    line: ln,
                }));
            }
            // `for int i = …`: the type says nothing new.
            let typed = matches!(c.peek(), Some(Tok::Ident(w)) if matches!(w.as_str(), "int" | "float" | "bool" | "string" | "color"));
            if typed && is_name(c.peek_at(1)) && c.peek_at(1) != Some(&Tok::Ident("in".into())) {
                c.pos += 1;
            }
            let var = c.ident("the loop variable")?;
            if c.eat_word("in") {
                let over = Self::expr(c)?;
                let body = self.body(indent, "for", ln)?;
                return Ok(Some(Stmt::ForIn {
                    idx: None,
                    var,
                    over,
                    body,
                    line: ln,
                }));
            }
            c.expect_op("=")?;
            let from = Self::expr(c)?;
            if !c.eat_word("to") {
                return Err(c.err("Expected 'to'."));
            }
            let to = Self::expr(c)?;
            let step = if c.eat_word("by") { Some(Self::expr(c)?) } else { None };
            let body = self.body(indent, "for", ln)?;
            return Ok(Some(Stmt::For {
                var,
                from,
                to,
                step,
                body,
                line: ln,
            }));
        }
        if c.eat_word("while") {
            let cond = Self::expr(c)?;
            let body = self.body(indent, "while", ln)?;
            return Ok(Some(Stmt::While { cond, body, line: ln }));
        }
        Ok(None)
    }

    /// The lines of the block below the current line, raw (type fields).
    fn sub_lines(&mut self, indent: usize) -> Vec<Line> {
        let mut out = Vec::new();
        while self.i < self.lines.len() && self.lines[self.i].indent > indent {
            out.push(self.lines[self.i].clone());
            self.i += 1;
        }
        out
    }

    fn is_func_def(toks: &[Tok]) -> bool {
        // name ( … ) => with the closing bracket matching the first one.
        let mut depth = 0;
        for (k, t) in toks.iter().enumerate().skip(1) {
            match t {
                Tok::Op("(") => depth += 1,
                Tok::Op(")") => {
                    depth -= 1;
                    if depth == 0 {
                        return matches!(toks.get(k + 1), Some(Tok::Op("=>")));
                    }
                }
                _ => {}
            }
        }
        false
    }

    /// An expression that may be an `if` or `switch` with blocks below.
    fn expr_tail(&mut self, c: &mut Cursor, indent: usize) -> Result<Expr, Error> {
        if c.eat_word("if") {
            return self.if_expr(c, indent);
        }
        if let Some(l) = self.loop_stmt(c, indent)? {
            return Ok(Expr::Loop(Box::new(l)));
        }
        if c.eat_word("switch") {
            let subject = if c.done() { None } else { Some(Box::new(Self::expr(c)?)) };
            let mut cases = Vec::new();
            if self.i < self.lines.len() && self.lines[self.i].indent == indent + 1 {
                while self.i < self.lines.len() && self.lines[self.i].indent == indent + 1 {
                    let line = self.lines[self.i].clone();
                    self.i += 1;
                    let mut lc = Cursor::on(&line, 0);
                    let cond = if lc.eat_op("=>") {
                        None
                    } else {
                        let e = Self::expr(&mut lc)?;
                        lc.expect_op("=>")?;
                        Some(e)
                    };
                    let body = if lc.done() {
                        self.sub_block(indent + 1)?
                    } else {
                        self.inline_body(&mut lc, indent + 1)?
                    };
                    cases.push((cond, body));
                }
            }
            return Ok(Expr::Switch(subject, cases));
        }
        let e = Self::expr(c)?;
        if !c.done() {
            return Err(c.err(format!("Unexpected {} here.", describe(c.peek().expect("not done")))));
        }
        Ok(e)
    }

    fn if_expr(&mut self, c: &mut Cursor, indent: usize) -> Result<Expr, Error> {
        let cond = Self::expr(c)?;
        if !c.done() {
            return Err(c.err(match c.peek() {
                Some(Tok::Op("=")) => "Use '==' to compare; '=' gives a name its value.",
                Some(Tok::Op(":")) => "Pine needs no ':' after an 'if': take it out.",
                Some(Tok::Op("{")) => "Pine has no braces: put the 'if' body on the following lines, indented.",
                // (A body indented by anything but 4 was joined to the 'if'.)
                _ if c.place(c.pos).line != c.line => {
                    return Err(Error::at(c.line, "Put the 'if' body on the following lines, indented."));
                }
                _ => "Put the 'if' body on the following lines, indented.",
            }));
        }
        let mut branches = vec![(cond, self.body(indent, "if", c.line)?)];
        let mut otherwise = None;
        while self.i < self.lines.len() && self.lines[self.i].indent == indent {
            let line = self.lines[self.i].clone();
            if !matches!(line.toks.first(), Some(Tok::Ident(w)) if w == "else") {
                break;
            }
            self.i += 1;
            let mut lc = Cursor::on(&line, 1);
            if lc.eat_word("if") {
                let cond = Self::expr(&mut lc)?;
                branches.push((cond, self.body(indent, "else if", lc.line)?));
            } else {
                otherwise = Some(self.body(indent, "else", lc.line)?);
                break;
            }
        }
        Ok(Expr::If(branches, otherwise))
    }

    // ---- expressions, by precedence

    fn expr(c: &mut Cursor) -> Result<Expr, Error> {
        let _deeper = Deeper::enter(c.line)?;
        Self::ternary(c)
    }

    fn ternary(c: &mut Cursor) -> Result<Expr, Error> {
        let cond = Self::or(c)?;
        if c.eat_op("?") {
            let _deeper = Deeper::enter(c.line)?;
            let a = Self::ternary(c)?;
            c.expect_op(":")?;
            let b = Self::ternary(c)?;
            return Ok(Expr::Ternary(Box::new(cond), Box::new(a), Box::new(b)));
        }
        Ok(cond)
    }

    fn or(c: &mut Cursor) -> Result<Expr, Error> {
        let mut e = Self::and(c)?;
        // Each link of a chain is one level deeper in the tree it makes.
        let mut chain = Vec::new();
        while c.eat_word("or") {
            chain.push(Deeper::enter(c.line)?);
            e = Expr::Binary("or", Box::new(e), Box::new(Self::and(c)?));
        }
        Ok(e)
    }

    fn and(c: &mut Cursor) -> Result<Expr, Error> {
        let mut e = Self::not(c)?;
        let mut chain = Vec::new();
        while c.eat_word("and") {
            chain.push(Deeper::enter(c.line)?);
            e = Expr::Binary("and", Box::new(e), Box::new(Self::not(c)?));
        }
        Ok(e)
    }

    fn not(c: &mut Cursor) -> Result<Expr, Error> {
        if c.eat_word("not") {
            let _deeper = Deeper::enter(c.line)?;
            return Ok(Expr::Unary("not", Box::new(Self::not(c)?)));
        }
        Self::equality(c)
    }

    fn equality(c: &mut Cursor) -> Result<Expr, Error> {
        let mut e = Self::comparison(c)?;
        let mut chain = Vec::new();
        while let Some(Tok::Op(o @ ("==" | "!="))) = c.peek() {
            let op = *o;
            c.pos += 1;
            chain.push(Deeper::enter(c.line)?);
            e = Expr::Binary(op, Box::new(e), Box::new(Self::comparison(c)?));
        }
        Ok(e)
    }

    fn comparison(c: &mut Cursor) -> Result<Expr, Error> {
        let mut e = Self::additive(c)?;
        let mut chain = Vec::new();
        while let Some(Tok::Op(o @ ("<" | ">" | "<=" | ">="))) = c.peek() {
            let op = *o;
            c.pos += 1;
            chain.push(Deeper::enter(c.line)?);
            e = Expr::Binary(op, Box::new(e), Box::new(Self::additive(c)?));
        }
        Ok(e)
    }

    fn additive(c: &mut Cursor) -> Result<Expr, Error> {
        let mut e = Self::multiplicative(c)?;
        let mut chain = Vec::new();
        while let Some(Tok::Op(o @ ("+" | "-"))) = c.peek() {
            let op = *o;
            c.pos += 1;
            chain.push(Deeper::enter(c.line)?);
            e = Expr::Binary(op, Box::new(e), Box::new(Self::multiplicative(c)?));
        }
        Ok(e)
    }

    fn multiplicative(c: &mut Cursor) -> Result<Expr, Error> {
        let mut e = Self::unary(c)?;
        let mut chain = Vec::new();
        while let Some(Tok::Op(o @ ("*" | "/" | "%"))) = c.peek() {
            let op = *o;
            c.pos += 1;
            chain.push(Deeper::enter(c.line)?);
            e = Expr::Binary(op, Box::new(e), Box::new(Self::unary(c)?));
        }
        Ok(e)
    }

    fn unary(c: &mut Cursor) -> Result<Expr, Error> {
        let _deeper = match c.peek() {
            Some(Tok::Op("-" | "+" | "!")) => Some(Deeper::enter(c.line)?),
            _ => None,
        };
        if c.eat_op("-") {
            return Ok(Expr::Unary("-", Box::new(Self::unary(c)?)));
        }
        if c.eat_op("+") {
            return Self::unary(c);
        }
        if c.eat_op("!") {
            return Ok(Expr::Unary("not", Box::new(Self::unary(c)?)));
        }
        Self::postfix(c)
    }

    fn postfix(c: &mut Cursor) -> Result<Expr, Error> {
        let mut e = Self::primary(c)?;
        loop {
            if c.eat_op("[") {
                let i = Self::expr(c)?;
                c.expect_op("]")?;
                e = Expr::Index(Box::new(e), Box::new(i));
            } else if matches!(c.peek(), Some(Tok::Op("."))) && matches!(c.peek_at(1), Some(Tok::Ident(_))) {
                c.pos += 1;
                let at = c.place(c.pos);
                let name = c.ident("a field or method name")?;
                if c.eat_op("(") {
                    let args = Self::args(c)?;
                    e = Expr::MethodCall {
                        recv: Box::new(e),
                        name: Name::new(name, at),
                        args,
                    };
                } else {
                    e = Expr::Dot(Box::new(e), name);
                }
            } else {
                break;
            }
        }
        Ok(e)
    }

    /// Call arguments after the opening bracket.
    fn args(c: &mut Cursor) -> Result<Vec<Arg>, Error> {
        let mut args = Vec::new();
        if c.eat_op(")") {
            return Ok(args);
        }
        loop {
            let named = matches!((c.peek(), c.peek_at(1)), (Some(Tok::Ident(_)), Some(Tok::Op("="))));
            let name = if named {
                let n = c.ident("an argument name")?;
                c.pos += 1;
                Some(n)
            } else {
                None
            };
            args.push(Arg {
                name,
                value: Self::expr(c)?,
            });
            if c.eat_op(")") {
                break;
            }
            if !c.eat_op(",") {
                return Err(c.err("Expected ',' or ')'."));
            }
        }
        Ok(args)
    }

    fn primary(c: &mut Cursor) -> Result<Expr, Error> {
        let Some(t) = c.next() else {
            return Err(c.err_back("The line ends too early."));
        };
        match t {
            Tok::Int(v) => Ok(Expr::Int(*v)),
            Tok::Float(v) => Ok(Expr::Float(*v)),
            Tok::Str(s) => Ok(Expr::Str(s.clone())),
            Tok::Color(v) => Ok(Expr::Color(*v)),
            Tok::Op("(") => {
                let e = Self::expr(c)?;
                c.expect_op(")")?;
                Ok(e)
            }
            Tok::Op("[") => {
                let mut items = Vec::new();
                if !c.eat_op("]") {
                    loop {
                        items.push(Self::expr(c)?);
                        if c.eat_op("]") {
                            break;
                        }
                        if !c.eat_op(",") {
                            return Err(c.err("Expected ',' or ']'."));
                        }
                    }
                }
                Ok(Expr::Tuple(items))
            }
            Tok::Ident(w) => {
                match w.as_str() {
                    "true" => return Ok(Expr::Bool(true)),
                    "false" => return Ok(Expr::Bool(false)),
                    "na" if !matches!(c.peek(), Some(Tok::Op("("))) => return Ok(Expr::Na),
                    "switch" if !matches!(c.peek(), Some(Tok::Ident(w)) if !KEYWORDS.contains(&w.as_str())) => {}
                    "if" | "switch" => {
                        return Err(c.err_back(format!(
                            "Put '{w}' at the start of a line, with its body indented below."
                        )));
                    }
                    _ => {}
                }
                let at = c.place(c.pos - 1);
                let mut name = w.clone();
                while matches!(c.peek(), Some(Tok::Op("."))) && matches!(c.peek_at(1), Some(Tok::Ident(_))) {
                    c.pos += 1;
                    if let Some(Tok::Ident(part)) = c.next() {
                        name.push('.');
                        name.push_str(part);
                    }
                }
                // Generic type arguments (array.new<float>, map.new<string, int>).
                if name.ends_with(".new") && matches!(c.peek(), Some(Tok::Op("<"))) {
                    let mut depth = 0;
                    let mut k = c.pos;
                    while let Some(t) = c.toks.get(k) {
                        match t {
                            Tok::Op("<") => depth += 1,
                            Tok::Op(">") => {
                                depth -= 1;
                                if depth == 0 {
                                    break;
                                }
                            }
                            Tok::Ident(_) | Tok::Op(",") | Tok::Op(".") => {}
                            _ => break,
                        }
                        k += 1;
                    }
                    if depth == 0 && matches!(c.toks.get(k + 1), Some(Tok::Op("("))) {
                        let generic: String = c.toks[c.pos + 1..k]
                            .iter()
                            .map(|t| match t {
                                Tok::Ident(w) => w.clone(),
                                Tok::Op(o) => o.to_string(),
                                _ => String::new(),
                            })
                            .collect();
                        c.pos = k + 1;
                        // Keep the element type for array.new<string> etc.
                        name = format!("{name}<{generic}>");
                    }
                }
                if c.eat_op("(") {
                    let args = Self::args(c)?;
                    return Ok(Expr::Call {
                        callee: Name::new(name, at),
                        args,
                    });
                }
                Ok(Expr::Name(Name::new(name, at)))
            }
            other => Err(c.err_back(format!("Unexpected {}.", describe(other)))),
        }
    }
}

/// Where a top-level `=>` is.
fn arrow(toks: &[Tok]) -> Option<usize> {
    let mut depth = 0i32;
    toks.iter().position(|t| {
        match t {
            Tok::Op("(" | "[") => depth += 1,
            Tok::Op(")" | "]") => depth -= 1,
            _ => {}
        }
        depth == 0 && *t == Tok::Op("=>")
    })
}

/// Open generic brackets in the statement being split.
fn generic_depth(parts: &[(Vec<Tok>, Vec<At>)]) -> i32 {
    let toks = parts.last().map(|p| p.0.as_slice()).unwrap_or(&[]);
    let mut d = 0;
    for w in toks.windows(2) {
        if w[1] == Tok::Op("<")
            && matches!(&w[0], Tok::Ident(x) if matches!(x.as_str(), "new" | "array" | "map" | "matrix"))
        {
            d += 1;
        } else if w[1] == Tok::Op(">") && d > 0 {
            d -= 1;
        }
    }
    d
}

fn describe(t: &Tok) -> String {
    match t {
        Tok::Ident(w) => format!("\"{w}\""),
        Tok::Int(i) => i.to_string(),
        Tok::Float(f) => f.to_string(),
        Tok::Str(s) => format!("\"{s}\""),
        Tok::Color(c) => format!("#{c:08X}"),
        Tok::Op(o) => format!("'{o}'"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lexer::lines;

    fn parse(s: &str) -> Block {
        Parser::new(lines(s).unwrap()).program().unwrap()
    }

    #[test]
    fn statements() {
        let b = parse(
            "indicator(\"T\", overlay = true)\nvar float acc = 0.0\nacc := acc + 1\n[m, s, h] = ta.macd(close, 12, 26, 9)\n\
             f(x, n = 2) => x * n\ng(a) =>\n    b = a + 1\n    b * 2\nx = if close > open\n    1\nelse if close < open\n    -1\nelse\n    0\n\
             for i = 0 to 3 by 1\n    acc += i\ny = switch\n    close > 1 => 1\n    => 0\nplot(close[1] + f(2), color = close > open ? color.green : color.red)",
        );
        assert_eq!(b.len(), 10);
        assert!(
            matches!(&b[1], Stmt::Decl { persist: Persist::Var, names, ty: Some(t), .. } if names == &["acc"] && t == "float")
        );
        assert!(matches!(&b[2], Stmt::Assign { op: ":=", .. }));
        assert!(matches!(&b[3], Stmt::Decl { names, .. } if names.len() == 3));
        assert!(matches!(&b[4], Stmt::Func { params, .. } if params.len() == 2 && params[1].1.is_some()));
        assert!(matches!(&b[5], Stmt::Func { body, .. } if body.len() == 2));
        assert!(matches!(&b[6], Stmt::Decl { value: Expr::If(br, Some(_)), .. } if br.len() == 2));
        assert!(matches!(&b[7], Stmt::For { body, .. } if body.len() == 1));
        assert!(matches!(&b[8], Stmt::Decl { value: Expr::Switch(None, cases), .. } if cases.len() == 2));
        let Stmt::Expr(Expr::Call { args, .. }, _) = &b[9] else {
            panic!()
        };
        assert_eq!(args[1].name.as_deref(), Some("color"));
        assert!(matches!(args[1].value, Expr::Ternary(..)));
    }

    #[test]
    fn types_methods_and_collections() {
        let b = parse(
            "type Point\n    float x = 0.0\n    int y\nmethod shift(Point this, float d) =>\n    this.x += d\n\
             Point p = Point.new(1.0, 2)\np.x := 3\na = array.new<float>(0)\nm = map.new<string, float>()\n\
             for [i, v] in a\n    p.shift(v)\nfor v in a\n    x = v\nv = a.get(0).x\nexport f(series float s) => s",
        );
        assert!(matches!(&b[0], Stmt::Type { fields, .. } if fields.len() == 2 && fields[0].default.is_some()));
        assert!(matches!(&b[1], Stmt::Func { method: true, params, .. } if params[0].2.as_deref() == Some("Point")));
        assert!(matches!(&b[2], Stmt::Decl { ty: Some(t), .. } if t == "Point"));
        assert!(matches!(&b[3], Stmt::Assign { name, .. } if name == "p.x"));
        assert!(matches!(&b[4], Stmt::Decl { value: Expr::Call { callee, .. }, .. } if callee == "array.new<float>"));
        assert!(
            matches!(&b[5], Stmt::Decl { value: Expr::Call { callee, .. }, .. } if callee == "map.new<string,float>")
        );
        assert!(matches!(&b[6], Stmt::ForIn { idx: Some(_), .. }));
        assert!(matches!(&b[7], Stmt::ForIn { idx: None, .. }));
        assert!(matches!(
            &b[8],
            Stmt::Decl {
                value: Expr::Dot(..),
                ..
            }
        ));
        assert!(matches!(&b[9], Stmt::Func { params, .. } if params[0].2.as_deref() == Some("float")));
    }

    #[test]
    fn deep_nesting_is_an_error_not_a_crash() {
        // Run on a thread with a small stack, as the app's workers have.
        std::thread::Builder::new()
            .stack_size(2 << 20)
            .spawn(|| {
                let deep = format!(
                    "//@version=5\nindicator(\"x\")\nplot({}close{})\n",
                    "(".repeat(5000),
                    ")".repeat(5000)
                );
                let e = crate::compile(&deep, "t", crate::Env::default())
                    .err()
                    .expect("an error");
                assert!(e.to_string().contains("nested too deeply"), "{e}");
                let minus = format!("//@version=5\nindicator(\"x\")\nplot({}close)\n", "-".repeat(5000));
                assert!(crate::compile(&minus, "t", crate::Env::default()).is_err());
                // Nesting a script really uses still works, and runs.
                let ok = format!(
                    "//@version=5\nindicator(\"x\")\nplot({}close{})\n",
                    "(".repeat(40),
                    ")".repeat(40)
                );
                let s = crate::compile(&ok, "t", crate::Env::default()).unwrap();
                let bars: Vec<opentern_core::Bar> = (0..50)
                    .map(|i| opentern_core::Bar {
                        time: i * 60_000,
                        open: 1.0,
                        high: 2.0,
                        low: 0.5,
                        close: 1.5,
                        quote_volume: None,
                        volume: 1.0,
                    })
                    .collect();
                let mut st = s.study(&opentern_series::study::Inputs::default());
                let _ = st.run(&bars, opentern_core::Timeframe::new(1, opentern_core::Unit::Minute));
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn long_chains_dont_overflow_the_stack() {
        // 500 links: just under MAX_DEPTH, and it must still compile and run
        // on a quarter of Windows' 1 MB main thread (as built for release;
        // a debug build's frames are several times the size).
        for n in [250, 500, 20_000] {
            let stack = if cfg!(debug_assertions) { 4 << 20 } else { 1 << 18 };
            let ok = std::thread::Builder::new()
                .stack_size(stack)
                .spawn(move || {
                    let src = format!("//@version=5\nindicator(\"x\")\nplot(close{})\n", " + close".repeat(n));
                    if let Ok(s) = crate::compile(&src, "t", crate::Env::default()) {
                        let bars: Vec<opentern_core::Bar> = (0..5)
                            .map(|i| opentern_core::Bar {
                                time: i * 60_000,
                                open: 1.0,
                                high: 2.0,
                                low: 0.5,
                                close: 1.5,
                                quote_volume: None,
                                volume: 1.0,
                            })
                            .collect();
                        let mut st = s.study(&opentern_series::study::Inputs::default());
                        let _ = st.run(&bars, opentern_core::Timeframe::new(1, opentern_core::Unit::Minute));
                    }
                })
                .unwrap()
                .join();
            assert!(ok.is_ok(), "{n} terms");
        }
    }

    #[test]
    fn errors_have_lines() {
        let e = Parser::new(lines("x = 1\nx = (2 3)\n").unwrap()).program().unwrap_err();
        assert_eq!(e.line, 2);
        let e = Parser::new(lines("x = f(2 3)").unwrap()).program().unwrap_err();
        assert_eq!(e.message, "Expected ',' or ')'.");
    }

    #[test]
    fn comparisons_are_not_generics() {
        let b = parse("x = close < open\ny = a.new < b");
        assert!(matches!(
            &b[0],
            Stmt::Decl {
                value: Expr::Binary("<", ..),
                ..
            }
        ));
        assert!(matches!(
            &b[1],
            Stmt::Decl {
                value: Expr::Binary("<", ..),
                ..
            }
        ));
    }
}
