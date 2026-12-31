//! Dimensions are numbers or expressions over the document's parameters (`"wall * 2 + 0.4"`).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::{Error, Param};

/// A dimension: a plain number, or an expression over the document's parameters.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Num {
    Val(f64),
    Expr(String),
}

impl From<f64> for Num {
    fn from(v: f64) -> Self {
        Num::Val(v)
    }
}

impl Num {
    pub const ZERO: Num = Num::Val(0.0);

    /// Reads what a user typed into a field: a number if it is one, else an expression.
    pub fn parse(text: &str) -> Num {
        let text = text.trim();
        match text.parse::<f64>() {
            Ok(v) if v.is_finite() => Num::Val(v),
            _ => Num::Expr(text.to_owned()),
        }
    }

    pub fn is_expr(&self) -> bool {
        matches!(self, Num::Expr(_))
    }

    /// This dimension moved by `delta`: numbers add up, expressions keep their formula.
    pub fn plus(&self, delta: f64) -> Num {
        match self {
            _ if delta == 0.0 => self.clone(),
            Num::Val(v) => Num::Val(tidy(v + delta)),
            Num::Expr(e) if delta < 0.0 => Num::Expr(format!("({e}) - {}", tidy(-delta))),
            Num::Expr(e) => Num::Expr(format!("({e}) + {}", tidy(delta))),
        }
    }
}

impl std::fmt::Display for Num {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Num::Val(v) => write!(f, "{}", tidy(*v)),
            Num::Expr(e) => f.write_str(e),
        }
    }
}

/// Rounds away float noise (1e-6 mm), so drags don't leave `12.000000000000002` in the file.
pub fn tidy(v: f64) -> f64 {
    let r = (v * 1e6).round() / 1e6;
    if r == 0.0 { 0.0 } else { r }
}

/// The values of a document's parameters.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Env(BTreeMap<String, f64>);

impl Env {
    /// Evaluates every parameter; they may refer to each other in any order.
    pub fn new(params: &[Param]) -> Result<Env, Error> {
        fn resolve(name: &str, params: &[Param], done: &mut BTreeMap<String, f64>, stack: &mut Vec<String>) -> Result<f64, Error> {
            if let Some(v) = done.get(name) {
                return Ok(*v);
            }
            let param = params.iter().find(|p| p.name == name).ok_or_else(|| Error::Expr(format!("unknown parameter `{name}`")))?;
            if stack.iter().any(|s| s == name) {
                return Err(Error::Expr(format!("parameter `{name}` refers to itself")));
            }
            stack.push(name.to_owned());
            let v = match &param.value {
                Num::Val(v) => *v,
                Num::Expr(e) => eval(e, &mut |n| resolve(n, params, done, stack))?,
            };
            stack.pop();
            done.insert(name.to_owned(), v);
            Ok(v)
        }
        let mut done = BTreeMap::new();
        for p in params {
            resolve(&p.name, params, &mut done, &mut Vec::new())?;
        }
        Ok(Env(done))
    }

    pub fn get(&self, n: &Num) -> Result<f64, Error> {
        match n {
            Num::Val(v) => Ok(*v),
            Num::Expr(e) => eval(e, &mut |name| self.0.get(name).copied().ok_or_else(|| Error::Expr(format!("unknown parameter `{name}`")))),
        }
    }

    pub fn vec<const N: usize>(&self, n: &[Num; N]) -> Result<[f64; N], Error> {
        let mut out = [0.0; N];
        for (o, n) in out.iter_mut().zip(n) {
            *o = self.get(n)?;
        }
        Ok(out)
    }

    pub fn values(&self) -> &BTreeMap<String, f64> {
        &self.0
    }
}

type Lookup<'a> = &'a mut dyn FnMut(&str) -> Result<f64, Error>;

/// Evaluates `text`. Operators: `+ - * / % ^`, parentheses. Functions: min max abs sqrt floor ceil round, sin cos tan asin acos atan (degrees). Constant: pi.
pub fn eval(text: &str, lookup: Lookup<'_>) -> Result<f64, Error> {
    let mut p = Parser { src: text, rest: text, lookup, depth: 0 };
    let v = p.sum()?;
    p.space();
    if !p.rest.is_empty() {
        return Err(p.fail(&format!("unexpected `{}`", p.rest)));
    }
    if !v.is_finite() {
        return Err(p.fail("is not a finite number"));
    }
    Ok(v)
}

struct Parser<'a, 'b> {
    src: &'a str,
    rest: &'a str,
    lookup: Lookup<'b>,
    depth: u32,
}

impl Parser<'_, '_> {
    fn fail(&self, what: &str) -> Error {
        Error::Expr(format!("`{}`: {what}", self.src))
    }

    fn space(&mut self) {
        self.rest = self.rest.trim_start();
    }

    fn take(&mut self, c: char) -> bool {
        self.space();
        match self.rest.strip_prefix(c) {
            Some(rest) => {
                self.rest = rest;
                true
            }
            None => false,
        }
    }

    fn sum(&mut self) -> Result<f64, Error> {
        self.depth += 1;
        if self.depth > 64 {
            return Err(self.fail("is nested too deeply"));
        }
        let mut v = self.product()?;
        loop {
            if self.take('+') {
                v += self.product()?;
            } else if self.take('-') {
                v -= self.product()?;
            } else {
                self.depth -= 1;
                return Ok(v);
            }
        }
    }

    fn product(&mut self) -> Result<f64, Error> {
        let mut v = self.unary()?;
        loop {
            if self.take('*') {
                v *= self.unary()?;
            } else if self.take('/') {
                v /= self.unary()?;
            } else if self.take('%') {
                v %= self.unary()?;
            } else {
                return Ok(v);
            }
        }
    }

    fn unary(&mut self) -> Result<f64, Error> {
        let mut sign = 1.0;
        loop {
            if self.take('-') {
                sign = -sign;
            } else if !self.take('+') {
                return Ok(sign * self.power()?);
            }
        }
    }

    fn power(&mut self) -> Result<f64, Error> {
        let base = self.atom()?;
        if self.take('^') { Ok(base.powf(self.unary()?)) } else { Ok(base) }
    }

    fn atom(&mut self) -> Result<f64, Error> {
        if self.take('(') {
            let v = self.sum()?;
            return if self.take(')') { Ok(v) } else { Err(self.fail("is missing `)`")) };
        }
        self.space();
        let rest = self.rest;
        let word = |f: fn(char) -> bool| rest.find(|c| !f(c)).unwrap_or(rest.len());
        let digits = word(|c| c.is_ascii_digit() || c == '.');
        if digits > 0 {
            let (n, rest) = self.rest.split_at(digits);
            self.rest = rest;
            return n.parse().map_err(|_| self.fail(&format!("`{n}` is not a number")));
        }
        let len = word(|c| c.is_alphanumeric() || c == '_');
        if len == 0 {
            return Err(self.fail("is incomplete"));
        }
        let (name, rest) = self.rest.split_at(len);
        self.rest = rest;
        if !self.take('(') {
            return if name == "pi" { Ok(std::f64::consts::PI) } else { (self.lookup)(name) };
        }
        let mut args = vec![self.sum()?];
        while self.take(',') {
            args.push(self.sum()?);
        }
        if !self.take(')') {
            return Err(self.fail("is missing `)`"));
        }
        Ok(match (name, args.as_slice()) {
            ("min", [first, more @ ..]) => more.iter().fold(*first, |a, b| a.min(*b)),
            ("max", [first, more @ ..]) => more.iter().fold(*first, |a, b| a.max(*b)),
            ("abs", [v]) => v.abs(),
            ("sqrt", [v]) => v.sqrt(),
            ("floor", [v]) => v.floor(),
            ("ceil", [v]) => v.ceil(),
            ("round", [v]) => v.round(),
            ("sin", [v]) => v.to_radians().sin(),
            ("cos", [v]) => v.to_radians().cos(),
            ("tan", [v]) => v.to_radians().tan(),
            ("asin", [v]) => v.asin().to_degrees(),
            ("acos", [v]) => v.acos().to_degrees(),
            ("atan", [v]) => v.atan().to_degrees(),
            _ => return Err(self.fail(&format!("no function `{name}` with {} argument(s)", args.len()))),
        })
    }
}
