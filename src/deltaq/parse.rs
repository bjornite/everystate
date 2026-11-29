//! The ΔQ block of a TLC configuration.
//!
//! Lines whose first keyword is `DELTAQ`, `DELTAQ_OPTIONS`, `DELTAQ_TARGET`, `DELTAQ_DEADLINE` or
//! `DELTAQ_REQUIRE` are read here and removed from the text the TLC parser sees (a blank line is left
//! behind, so later line numbers do not move). A line that assigns a constant of one of those names
//! (`DELTAQ = 1`, `DELTAQ_TARGET = TRUE`) is left for TLC. Ordinary checking never looks at the parsed
//! block, so a configuration without these lines is unchanged.
//!
//! ```text
//! DELTAQ_OPTIONS dt = 1, horizon = 256, unroll = 32, limit = 100000
//! DELTAQ Send   = seq(det(1), first(lose(0.2, exp(0.05)), lose(0.1, exp(0.02)))) weight 1
//! DELTAQ GiveUp = det(30) weight 0.2
//! DELTAQ_TARGET Done
//! DELTAQ_DEADLINE 100
//! DELTAQ_REQUIRE 0.95 BY 200, FAIL <= 0.01
//! ```
//!
//! Expressions:
//!
//! | form | meaning |
//! |---|---|
//! | `det(d)` | delay exactly `d` |
//! | `uniform(a, b)` | uniform on `[a, b]` |
//! | `exp(rate)` | exponential with that rate |
//! | `emp(t₁, t₂, …)` | empirical samples |
//! | `fail` | never completes |
//! | `lose(p, q)` | with probability `p` never, otherwise `q` |
//! | `seq(q₁, q₂, …)` | sequential composition |
//! | `first(q₁, q₂, …)` | first-to-finish (`race` is a synonym) |
//! | `all(q₁, q₂, …)` | all-to-finish |
//! | `mix(p₁, q₁, p₂, q₂, …)` | probabilistic choice; the `pᵢ` are normalized |
//!
//! `weight w` after an action's expression is that action's weight in the probabilistic choice among
//! the actions enabled in a state (default 1). It is not part of the ΔQ.

use super::{DeltaQ, Grid};
use crate::intern::{err, R};

/// One annotated action.
#[derive(Clone, Debug)]
pub struct ActionAnn {
    pub name: String,
    pub source: String,
    pub weight: f64,
    pub dq: DeltaQ,
}

/// Everything the configuration said about quality attenuation. `present` is false when the file has
/// no ΔQ lines; model checking then behaves exactly as before.
#[derive(Clone, Debug)]
pub struct DeltaqSpec {
    pub present: bool,
    pub dt: f64,
    pub horizon: f64,
    pub unroll: u32,
    pub limit: usize,
    pub actions: Vec<ActionAnn>,
    pub targets: Vec<String>,
    pub deadlines: Vec<f64>,
    /// `(probability, deadline)` milestones of the timeliness requirement.
    pub milestones: Vec<(f64, f64)>,
    pub fail_at_most: Option<f64>,
    pub grid: Grid,
}

impl Default for DeltaqSpec {
    fn default() -> Self {
        let dt = 1.0;
        let horizon = 256.0;
        DeltaqSpec {
            present: false,
            dt,
            horizon,
            unroll: 32,
            limit: 100_000,
            actions: vec![],
            targets: vec![],
            deadlines: vec![],
            milestones: vec![],
            fail_at_most: None,
            grid: Grid::new(dt, horizon).expect("default grid"),
        }
    }
}

/// Split a configuration into the TLC text and the ΔQ lines (1-based line number, comment-stripped).
pub fn split_deltaq(src: &str) -> R<(String, Vec<(u32, String)>)> {
    let mut tlc = String::new();
    let mut dq = Vec::new();
    let mut depth = 0i32;
    let mut line_no = 1u32;
    for line in src.split_inclusive('\n') {
        let (code, next_depth) = strip_comments(line, depth);
        let take = depth == 0 && is_deltaq_line(&code);
        if take {
            if line.contains("(*") || line.contains("*)") {
                return err("config", format!("TLC found an error in the configuration file at line {line_no}\nA ΔQ line cannot contain a block comment."));
            }
            dq.push((line_no, code.trim().to_string()));
            if line.ends_with('\n') {
                tlc.push('\n');
            }
        } else {
            tlc.push_str(line);
        }
        depth = next_depth;
        if line.ends_with('\n') {
            line_no += 1;
        }
    }
    Ok((tlc, dq))
}

fn strip_comments(line: &str, mut depth: i32) -> (String, i32) {
    let s: Vec<char> = line.chars().collect();
    let mut i = 0;
    let mut out = String::new();
    while i < s.len() {
        if s[i] == '\n' {
            break;
        }
        if depth > 0 {
            if s[i] == '(' && i + 1 < s.len() && s[i + 1] == '*' {
                depth += 1;
                i += 2;
                continue;
            }
            if s[i] == '*' && i + 1 < s.len() && s[i + 1] == ')' {
                depth -= 1;
                i += 2;
                continue;
            }
            i += 1;
            continue;
        }
        if s[i] == '\\' && i + 1 < s.len() && s[i + 1] == '*' {
            break;
        }
        if s[i] == '(' && i + 1 < s.len() && s[i + 1] == '*' {
            depth += 1;
            i += 2;
            continue;
        }
        out.push(s[i]);
        i += 1;
    }
    (out, depth)
}

/// `DELTAQ Name = …` is an annotation. `DELTAQ = …` is a constant named DELTAQ and stays with TLC.
fn is_deltaq_line(code: &str) -> bool {
    let mut toks = code.split_whitespace();
    let first = match toks.next() {
        Some(t) => t,
        None => return false,
    };
    let second = toks.next().unwrap_or("");
    let assigns = second == "=" || second == "<-" || second.starts_with('(');
    match first {
        "DELTAQ" => !assigns && is_name(second),
        "DELTAQ_OPTIONS" | "DELTAQ_TARGET" | "DELTAQ_DEADLINE" | "DELTAQ_REQUIRE" => !assigns,
        _ => false,
    }
}

fn is_name(s: &str) -> bool {
    s.chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
}

struct RawAnn {
    line: u32,
    name: String,
    source: String,
    weight: f64,
}

/// Parse the lines [`split_deltaq`] extracted. An empty list is an absent block.
pub fn parse_lines(lines: &[(u32, String)]) -> R<DeltaqSpec> {
    if lines.is_empty() {
        return Ok(DeltaqSpec::default());
    }
    let mut spec = DeltaqSpec::default();
    spec.present = true;
    let mut raw: Vec<RawAnn> = vec![];
    let mut saw_options = false;
    let mut saw_fail = false;
    for (line, text) in lines {
        let text = text.trim();
        if let Some(rest) = text.strip_prefix("DELTAQ_OPTIONS") {
            if saw_options {
                return bad(*line, "DELTAQ_OPTIONS is repeated");
            }
            saw_options = true;
            parse_options(*line, rest.trim(), &mut spec)?;
        } else if let Some(rest) = text.strip_prefix("DELTAQ_TARGET") {
            for name in rest.split_whitespace() {
                if !is_name(name) {
                    return bad(*line, "DELTAQ_TARGET expects the name of a state predicate");
                }
                if !spec.targets.iter().any(|t| t == name) {
                    spec.targets.push(name.to_string());
                }
            }
            if rest.split_whitespace().next().is_none() {
                return bad(*line, "DELTAQ_TARGET expects the name of a state predicate");
            }
        } else if let Some(rest) = text.strip_prefix("DELTAQ_DEADLINE") {
            let mut p = Parser {
                s: rest.as_bytes(),
                i: 0,
                line: *line,
            };
            if p.eof() {
                return bad(*line, "DELTAQ_DEADLINE expects one or more times");
            }
            while !p.eof() {
                let t = p.number()?;
                if !(t.is_finite() && t >= 0.0) {
                    return bad(*line, "a deadline must be a finite number >= 0");
                }
                spec.deadlines.push(t);
                p.skip_sep();
            }
        } else if let Some(rest) = text.strip_prefix("DELTAQ_REQUIRE") {
            parse_require(*line, rest.trim(), &mut spec, &mut saw_fail)?;
        } else if let Some(rest) = text.strip_prefix("DELTAQ") {
            let rest = rest.trim();
            let (name, expr) = rest
                .split_once('=')
                .ok_or_else(|| box_bad(*line, "expected DELTAQ <action> = <expression>"))?;
            let name = name.trim();
            if !valid_action_key(name) {
                return bad(*line, "the action name is not an identifier (optionally with parameters, as in Foo(1))");
            }
            let (source, weight) = split_weight(*line, expr.trim())?;
            if source.is_empty() {
                return bad(*line, "expected an expression after '='");
            }
            if raw.iter().any(|a| a.name == name) {
                return bad(*line, &format!("the action {name} is annotated twice"));
            }
            raw.push(RawAnn {
                line: *line,
                name: name.to_string(),
                source: source.to_string(),
                weight,
            });
        } else {
            return bad(*line, "expected a DELTAQ line");
        }
    }
    spec.grid = Grid::new(spec.dt, spec.horizon).map_err(|m| box_bad(lines[0].0, &m))?;
    if spec.unroll < 1 || spec.unroll > 10_000 {
        return bad(lines[0].0, "unroll must be between 1 and 10000");
    }
    if spec.limit < 1 {
        return bad(lines[0].0, "limit must be at least 1");
    }
    spec.deadlines
        .sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    spec.deadlines.dedup_by(|a, b| (*a - *b).abs() < 1e-12);
    for ann in raw {
        let expr = parse_expr(ann.line, &ann.source)?;
        let dq = expr.eval(&spec.grid).map_err(|m| box_bad(ann.line, &m))?;
        spec.actions.push(ActionAnn {
            name: ann.name,
            source: ann.source,
            weight: ann.weight,
            dq,
        });
    }
    Ok(spec)
}

fn valid_action_key(name: &str) -> bool {
    let bytes = name.as_bytes();
    if bytes.is_empty() || !(bytes[0].is_ascii_alphabetic() || bytes[0] == b'_') {
        return false;
    }
    bytes.iter().all(|c| {
        c.is_ascii_alphanumeric()
            || *c == b'_'
            || *c == b'('
            || *c == b')'
            || *c == b','
            || *c == b' '
            || *c == b'.'
    })
}

fn parse_options(line: u32, body: &str, spec: &mut DeltaqSpec) -> R<()> {
    let mut p = Parser {
        s: body.as_bytes(),
        i: 0,
        line,
    };
    if p.eof() {
        return bad(line, "DELTAQ_OPTIONS expects dt, horizon, unroll or limit");
    }
    while !p.eof() {
        let key = p.ident()?;
        p.expect(b'=')?;
        let val = p.number()?;
        match key.as_str() {
            "dt" => {
                if !(val.is_finite() && val > 0.0) {
                    return bad(line, "dt must be a positive finite number");
                }
                spec.dt = val;
            }
            "horizon" => {
                if !(val.is_finite() && val >= 0.0) {
                    return bad(line, "horizon must be a finite number >= 0");
                }
                spec.horizon = val;
            }
            "unroll" => {
                spec.unroll = whole(line, val, "unroll")?;
            }
            "limit" => {
                let n = whole(line, val, "limit")?;
                spec.limit = n as usize;
            }
            other => {
                return bad(
                    line,
                    &format!("unknown ΔQ option {other} (expected dt, horizon, unroll or limit)"),
                )
            }
        }
        p.skip_sep();
    }
    Ok(())
}

fn whole(line: u32, val: f64, what: &str) -> R<u32> {
    if val.is_finite() && val >= 0.0 && val <= u32::MAX as f64 && val.fract() == 0.0 {
        Ok(val as u32)
    } else {
        bad(line, &format!("{what} must be a whole number"))
    }
}

fn parse_require(line: u32, body: &str, spec: &mut DeltaqSpec, saw_fail: &mut bool) -> R<()> {
    let mut p = Parser {
        s: body.as_bytes(),
        i: 0,
        line,
    };
    if p.eof() {
        return bad(line, "DELTAQ_REQUIRE expects `p BY t` or `FAIL <= p`");
    }
    while !p.eof() {
        if p.starts_with_ident("FAIL") || p.starts_with_ident("failure") {
            let _ = p.ident()?;
            p.skip();
            if p.eat(b'<') {
                p.expect(b'=')?;
            } else {
                return bad(line, "write a failure bound as FAIL <= p");
            }
            if *saw_fail {
                return bad(line, "the failure bound is repeated");
            }
            *saw_fail = true;
            let f = p.number()?;
            if !(f.is_finite() && (0.0..=1.0).contains(&f)) {
                return bad(line, "FAIL <= p needs a probability between 0 and 1");
            }
            spec.fail_at_most = Some(f);
        } else {
            let prob = p.number()?;
            let by = p.ident()?;
            if by != "BY" && by != "by" {
                return bad(line, "write a milestone as `p BY t`");
            }
            let t = p.number()?;
            if !(prob.is_finite() && prob > 0.0 && prob <= 1.0) {
                return bad(line, "a milestone probability must be in (0, 1]");
            }
            if !(t.is_finite() && t >= 0.0) {
                return bad(line, "a milestone time must be a finite number >= 0");
            }
            spec.milestones.push((prob, t));
        }
        p.skip_sep();
    }
    Ok(())
}

/// Split a trailing `weight <number>` that is not nested in parentheses.
fn split_weight(line: u32, expr: &str) -> R<(&str, f64)> {
    let bytes = expr.as_bytes();
    let mut depth = 0i32;
    let mut at = None;
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'(' => depth += 1,
            b')' => depth -= 1,
            _ if depth == 0 && expr[i..].starts_with("weight") => {
                let boundary_before = i == 0 || !bytes[i - 1].is_ascii_alphanumeric();
                let after = i + "weight".len();
                let boundary_after = after >= bytes.len() || !bytes[after].is_ascii_alphanumeric();
                if boundary_before && boundary_after {
                    at = Some(i);
                }
            }
            _ => {}
        }
        i += 1;
    }
    match at {
        None => Ok((expr, 1.0)),
        Some(i) => {
            let w = expr[i + "weight".len()..].trim();
            if w.is_empty() {
                return bad(line, "expected a number after weight");
            }
            let mut p = Parser {
                s: w.as_bytes(),
                i: 0,
                line,
            };
            let weight = p.number()?;
            p.skip();
            if !p.eof() {
                return bad(line, "unexpected text after the weight");
            }
            if !(weight.is_finite() && weight > 0.0) {
                return bad(line, "a weight must be a finite number > 0");
            }
            Ok((expr[..i].trim(), weight))
        }
    }
}

#[derive(Clone, Debug)]
enum Expr {
    Det(f64),
    Uniform(f64, f64),
    Exp(f64),
    Emp(Vec<f64>),
    Fail,
    Lose(f64, Box<Expr>),
    Seq(Vec<Expr>),
    First(Vec<Expr>),
    All(Vec<Expr>),
    Mix(Vec<(f64, Expr)>),
}

impl Expr {
    fn eval(&self, grid: &Grid) -> Result<DeltaQ, String> {
        Ok(match self {
            Expr::Det(d) => DeltaQ::det(grid, *d)?,
            Expr::Uniform(a, b) => DeltaQ::uniform(grid, *a, *b)?,
            Expr::Exp(r) => DeltaQ::exp(grid, *r)?,
            Expr::Emp(xs) => DeltaQ::empirical(grid, xs)?,
            Expr::Fail => DeltaQ::never(grid),
            Expr::Lose(p, q) => q.eval(grid)?.lose(*p)?,
            Expr::Seq(xs) => DeltaQ::seq_all(&eval_all(xs, grid)?)?,
            Expr::First(xs) => DeltaQ::first(&eval_all(xs, grid)?)?,
            Expr::All(xs) => DeltaQ::all(&eval_all(xs, grid)?)?,
            Expr::Mix(xs) => {
                let mut parts = Vec::with_capacity(xs.len());
                for (w, e) in xs {
                    parts.push((*w, e.eval(grid)?));
                }
                DeltaQ::mix(&parts)?
            }
        })
    }
}

fn eval_all(xs: &[Expr], grid: &Grid) -> Result<Vec<DeltaQ>, String> {
    xs.iter().map(|e| e.eval(grid)).collect()
}

fn parse_expr(line: u32, src: &str) -> R<Expr> {
    let mut p = Parser {
        s: src.as_bytes(),
        i: 0,
        line,
    };
    let e = p.expr()?;
    p.skip();
    if !p.eof() {
        return bad(
            line,
            &format!("unexpected text '{}' after the expression", rest(src, p.i)),
        );
    }
    Ok(e)
}

fn rest(src: &str, i: usize) -> String {
    src.get(i..).unwrap_or("").chars().take(40).collect()
}

struct Parser<'a> {
    s: &'a [u8],
    i: usize,
    line: u32,
}

impl<'a> Parser<'a> {
    fn eof(&mut self) -> bool {
        self.skip();
        self.i >= self.s.len()
    }
    fn skip(&mut self) {
        while self.i < self.s.len() && self.s[self.i].is_ascii_whitespace() {
            self.i += 1;
        }
    }
    fn skip_sep(&mut self) {
        self.skip();
        if self.i < self.s.len() && self.s[self.i] == b',' {
            self.i += 1;
            self.skip();
        }
    }
    fn eat(&mut self, c: u8) -> bool {
        self.skip();
        if self.i < self.s.len() && self.s[self.i] == c {
            self.i += 1;
            true
        } else {
            false
        }
    }
    fn expect(&mut self, c: u8) -> R<()> {
        if self.eat(c) {
            Ok(())
        } else {
            bad(self.line, &format!("expected '{}'", c as char))
        }
    }
    fn ident(&mut self) -> R<String> {
        self.skip();
        let start = self.i;
        if self.i >= self.s.len() || !self.s[self.i].is_ascii_alphabetic() {
            return bad(self.line, "expected a name");
        }
        while self.i < self.s.len()
            && (self.s[self.i].is_ascii_alphanumeric() || self.s[self.i] == b'_')
        {
            self.i += 1;
        }
        Ok(std::str::from_utf8(&self.s[start..self.i])
            .unwrap_or("")
            .to_string())
    }
    fn starts_with_ident(&mut self, word: &str) -> bool {
        self.skip();
        let w = word.as_bytes();
        self.s[self.i..].starts_with(w)
            && (self.i + w.len() >= self.s.len()
                || !self.s[self.i + w.len()].is_ascii_alphanumeric())
    }
    fn number(&mut self) -> R<f64> {
        self.skip();
        let start = self.i;
        if self.i < self.s.len() && (self.s[self.i] == b'+' || self.s[self.i] == b'-') {
            self.i += 1;
        }
        let digits = self.i;
        while self.i < self.s.len() && self.s[self.i].is_ascii_digit() {
            self.i += 1;
        }
        let mut saw_digit = self.i > digits;
        if self.i < self.s.len() && self.s[self.i] == b'.' {
            self.i += 1;
            let frac = self.i;
            while self.i < self.s.len() && self.s[self.i].is_ascii_digit() {
                self.i += 1;
            }
            saw_digit |= self.i > frac;
        }
        if !saw_digit {
            return bad(self.line, "expected a number");
        }
        if self.i < self.s.len() && (self.s[self.i] == b'e' || self.s[self.i] == b'E') {
            let mark = self.i;
            self.i += 1;
            if self.i < self.s.len() && (self.s[self.i] == b'+' || self.s[self.i] == b'-') {
                self.i += 1;
            }
            let exp = self.i;
            while self.i < self.s.len() && self.s[self.i].is_ascii_digit() {
                self.i += 1;
            }
            if self.i == exp {
                self.i = mark;
            }
        }
        let text = std::str::from_utf8(&self.s[start..self.i]).unwrap_or("");
        text.parse::<f64>()
            .map_err(|_| box_bad(self.line, &format!("'{text}' is not a number")))
    }
    fn expr(&mut self) -> R<Expr> {
        self.skip();
        if self.eat(b'(') {
            let e = self.expr()?;
            self.expect(b')')?;
            return Ok(e);
        }
        let name = self.ident()?;
        if name == "fail" && !self.looking_at(b'(') {
            return Ok(Expr::Fail);
        }
        self.expect(b'(')?;
        let e = match name.as_str() {
            "det" => Expr::Det(self.number()?),
            "uniform" => {
                let a = self.number()?;
                self.expect(b',')?;
                Expr::Uniform(a, self.number()?)
            }
            "exp" | "exponential" => Expr::Exp(self.number()?),
            "emp" | "empirical" => {
                let mut xs = vec![self.number()?];
                while self.eat(b',') {
                    if self.looking_at(b')') {
                        break;
                    }
                    xs.push(self.number()?);
                }
                Expr::Emp(xs)
            }
            "fail" => Expr::Fail,
            "lose" => {
                let p = self.number()?;
                self.expect(b',')?;
                Expr::Lose(p, Box::new(self.expr()?))
            }
            "seq" => Expr::Seq(self.expr_list()?),
            "first" | "race" => Expr::First(self.expr_list()?),
            "all" => Expr::All(self.expr_list()?),
            "mix" => Expr::Mix(self.mix_list()?),
            other => return bad(self.line, &format!("unknown ΔQ operator {other}")),
        };
        self.expect(b')')?;
        Ok(e)
    }
    fn looking_at(&mut self, c: u8) -> bool {
        self.skip();
        self.i < self.s.len() && self.s[self.i] == c
    }
    fn expr_list(&mut self) -> R<Vec<Expr>> {
        let mut xs = vec![self.expr()?];
        while self.eat(b',') {
            if self.looking_at(b')') {
                break;
            }
            xs.push(self.expr()?);
        }
        Ok(xs)
    }
    fn mix_list(&mut self) -> R<Vec<(f64, Expr)>> {
        let mut xs = vec![];
        loop {
            let w = self.number()?;
            self.expect(b',')?;
            xs.push((w, self.expr()?));
            if !self.eat(b',') {
                break;
            }
            if self.looking_at(b')') {
                break;
            }
        }
        Ok(xs)
    }
}

fn bad<T>(line: u32, msg: &str) -> R<T> {
    err(
        "config",
        format!("TLC found an error in the configuration file at line {line}\n{msg}"),
    )
}

fn box_bad(line: u32, msg: &str) -> Box<crate::intern::Fail> {
    bad::<()>(line, msg).unwrap_err()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cfg::parse_config;
    use crate::intern::Fail;

    #[test]
    fn tlc_config_is_unchanged_without_deltaq_lines() {
        let src = include_str!("../../examples/Counter.cfg");
        let cfg = parse_config(src).unwrap();
        assert!(!cfg.deltaq.present);
        assert_eq!(
            cfg.invariants,
            vec!["TypeOK".to_string(), "NeverFour".to_string()]
        );
        assert_eq!(cfg.spec.as_deref(), Some("Spec"));
        assert_eq!(cfg.check_deadlock, Some(false));
    }

    #[test]
    fn a_constant_named_deltaq_stays_a_constant() {
        let cfg = parse_config("CONSTANT DELTAQ = TRUE\nINIT Init\n").unwrap();
        assert!(!cfg.deltaq.present);
        assert_eq!(cfg.constants.len(), 1);
        assert_eq!(cfg.constants[0].name, "DELTAQ");
        let hidden = parse_config("(*\nDELTAQ Send = det(1)\n*)\nINIT Init\n").unwrap();
        assert!(!hidden.deltaq.present);
        assert_eq!(hidden.init.as_deref(), Some("Init"));
        let commented = parse_config("\\* DELTAQ Send = det(1)\nINIT Init\n").unwrap();
        assert!(!commented.deltaq.present);
    }

    #[test]
    fn annotations_parse_and_leave_the_tlc_part() {
        let src = "\
SPECIFICATION Spec
INVARIANT TypeOK
DELTAQ_OPTIONS dt = 1, horizon = 40, unroll = 8, limit = 1000
DELTAQ Send = seq(det(1), first(lose(0.2, exp(0.05)), lose(0.1, exp(0.02)))) weight 3
DELTAQ Retry = det(30) weight 0.5
DELTAQ_TARGET Done Ready
DELTAQ_DEADLINE 10 25
DELTAQ_REQUIRE 0.5 BY 10, 0.95 BY 30, FAIL <= 0.01
CHECK_DEADLOCK FALSE
";
        let cfg = parse_config(src).unwrap();
        assert!(cfg.deltaq.present);
        assert_eq!(cfg.spec.as_deref(), Some("Spec"));
        assert_eq!(cfg.invariants, vec!["TypeOK".to_string()]);
        assert_eq!(cfg.check_deadlock, Some(false));
        let d = &cfg.deltaq;
        assert_eq!(d.unroll, 8);
        assert_eq!(d.limit, 1000);
        assert_eq!(d.targets, vec!["Done".to_string(), "Ready".to_string()]);
        assert_eq!(d.deadlines, vec![10.0, 25.0]);
        assert_eq!(d.milestones.len(), 2);
        assert_eq!(d.fail_at_most, Some(0.01));
        assert_eq!(d.actions.len(), 2);
        assert!((d.actions[0].weight - 3.0).abs() < 1e-12);
        // race failure is 0.2 * 0.1, then seq with det(1) keeps it
        let q = &d.actions[0].dq;
        assert!((q.fail() - 0.02).abs() < 1e-9, "{}", q.fail());
        assert!((q.cdf(0.0) - 0.0).abs() < 1e-9);
        // a lost request has not completed at time 0; the send delay is 1, so CDF(0) is 0
        assert!(q.cdf(1.0) < 0.02);
    }

    #[test]
    fn duplicate_and_unknown_operators_are_errors() {
        let msg = fail_msg(must_err(parse_config(
            "DELTAQ A = det(1)\nDELTAQ A = det(2)\n",
        )));
        assert!(msg.contains("twice"), "{msg}");
        let msg = fail_msg(must_err(parse_config("DELTAQ A = no_such(1)\n")));
        assert!(msg.contains("unknown"), "{msg}");
    }

    fn must_err<T>(r: Result<T, Box<Fail>>) -> Box<Fail> {
        match r {
            Err(e) => e,
            Ok(_) => panic!("expected a configuration error"),
        }
    }
    fn fail_msg(e: Box<Fail>) -> String {
        match *e {
            Fail::Tla(t) => t.msg,
            Fail::Check { message, .. } => message,
            Fail::Found => "found".into(),
        }
    }
}
