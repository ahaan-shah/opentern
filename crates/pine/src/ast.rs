//! The syntax tree.

use crate::At;

/// A name in the source and where it's written. Only the text counts when
/// trees are compared or printed.
#[derive(Clone, Default)]
pub struct Name {
    text: String,
    pub at: At,
}

impl Name {
    pub fn new(text: String, at: At) -> Name {
        Name { text, at }
    }
}

impl From<String> for Name {
    fn from(text: String) -> Name {
        Name {
            text,
            at: At::default(),
        }
    }
}

impl std::ops::Deref for Name {
    type Target = String;
    fn deref(&self) -> &String {
        &self.text
    }
}

impl PartialEq for Name {
    fn eq(&self, o: &Name) -> bool {
        self.text == o.text
    }
}

impl PartialEq<str> for Name {
    fn eq(&self, o: &str) -> bool {
        self.text == o
    }
}

impl std::fmt::Display for Name {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.text)
    }
}

impl std::fmt::Debug for Name {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.text.fmt(f)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Expr {
    Int(i64),
    Float(f64),
    Str(String),
    Bool(bool),
    Color(u32),
    Na,
    /// A name, possibly dotted: `close`, `color.red`, `ta.tr`, `p.x`.
    Name(Name),
    Call {
        callee: Name,
        args: Vec<Arg>,
    },
    /// `x[n]`
    Index(Box<Expr>, Box<Expr>),
    /// `expr.field` after a call or index (`a.get(0).x`).
    Dot(Box<Expr>, String),
    /// `expr.method(args)` after a call or index.
    MethodCall {
        recv: Box<Expr>,
        name: Name,
        args: Vec<Arg>,
    },
    Unary(&'static str, Box<Expr>),
    Binary(&'static str, Box<Expr>, Box<Expr>),
    Ternary(Box<Expr>, Box<Expr>, Box<Expr>),
    If(Vec<(Expr, Block)>, Option<Block>),
    Switch(Option<Box<Expr>>, Vec<(Option<Expr>, Block)>),
    /// A `for`/`while` used as a value: its last iteration's.
    Loop(Box<Stmt>),
    /// `[a, b]` as a value (tuple returns, array literals in options).
    Tuple(Vec<Expr>),
}

impl Expr {
    /// Where it's written, for a name or a call.
    pub fn at(&self) -> Option<At> {
        match self {
            Expr::Name(n) | Expr::Call { callee: n, .. } | Expr::MethodCall { name: n, .. } => {
                (n.at.line > 0).then_some(n.at)
            }
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Arg {
    pub name: Option<String>,
    pub value: Expr,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Persist {
    No,
    Var,
    Varip,
}

/// A parameter: name, default, type, and whether it only takes values that
/// stay the same on every bar (`simple`, `const`).
pub type Param = (String, Option<Expr>, Option<String>, bool);

#[derive(Clone, Debug, PartialEq)]
pub struct TypeField {
    pub name: String,
    pub default: Option<Expr>,
    pub ty: Option<String>,
    pub varip: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Stmt {
    Decl {
        persist: Persist,
        names: Vec<String>,
        /// The declared type, if written (`float x = …`, `Point p = …`).
        ty: Option<String>,
        /// An explicitly chart-dependent qualifier (simple or series).
        chart_qualified: bool,
        value: Expr,
        line: usize,
        /// Where the names start.
        at: At,
    },
    /// `name := value` (also `+=` etc.); `name` may be dotted (`p.x`).
    Assign {
        name: String,
        op: &'static str,
        value: Expr,
        line: usize,
        at: At,
    },
    /// `expr.field := value` where `expr` isn't a plain name
    /// (`a.get(0).x := 1`).
    AssignField {
        obj: Expr,
        field: String,
        op: &'static str,
        value: Expr,
        line: usize,
    },
    Expr(Expr, usize),
    For {
        var: String,
        from: Expr,
        to: Expr,
        step: Option<Expr>,
        body: Block,
        line: usize,
    },
    /// `for x in arr` / `for [i, x] in arr`.
    ForIn {
        idx: Option<String>,
        var: String,
        over: Expr,
        body: Block,
        line: usize,
    },
    While {
        cond: Expr,
        body: Block,
        line: usize,
    },
    Break,
    Continue,
    Func {
        name: String,
        params: Vec<Param>,
        body: Block,
        line: usize,
        method: bool,
    },
    /// `type Name` with its fields.
    Type {
        name: String,
        fields: Vec<TypeField>,
        line: usize,
    },
    /// `enum Name` with members and their titles (the member's name when
    /// no title is given).
    Enum {
        name: String,
        members: Vec<(String, String)>,
        line: usize,
    },
    Import {
        path: String,
        alias: String,
        line: usize,
    },
}

pub type Block = Vec<Stmt>;
