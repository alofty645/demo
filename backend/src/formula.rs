//! Calculated columns: a `formula` field holds an arithmetic expression over
//! the record's own number and date columns, worked out whenever the record
//! is read. Nothing is stored in `items.properties`.
//!
//! Expressions use `+ - * /`, parentheses, numbers, column references and a
//! few functions. A column is named by its key (`weight_kg`) or by its name
//! in square brackets (`[Weight kg]`); saved expressions always use keys.
//! Dates count as days, so `[Due] - [Planned]` is a number of days.
//!
//! Functions: `round(x)` / `round(x, places)`, `abs(x)`, `min(a, b, …)`,
//! `max(a, b, …)`, `today()`.
//!
//! A missing value or a division by zero gives a blank result.

use chrono::{NaiveDate, Utc};
use serde_json::Value;

use crate::dates::parse_date;
use crate::models::FieldDefinition;

/// Column types a formula can read.
pub const INPUT_TYPES: [&str; 3] = ["number", "unit_number", "date"];
const MAX_LEN: usize = 500;
const FUNCTIONS: [&str; 5] = ["round", "abs", "min", "max", "today"];

#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    Num(f64),
    Col(String),
    Neg(Box<Expr>),
    Bin(char, Box<Expr>, Box<Expr>),
    Call(String, Vec<Expr>),
}

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Num(f64),
    Ident(String),
    Bracket(String),
    Op(char),
}

fn tokenize(s: &str) -> Result<Vec<Tok>, String> {
    let mut out = Vec::new();
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            i += 1;
        } else if c.is_ascii_digit()
            || (c == '.' && chars.get(i + 1).is_some_and(|d| d.is_ascii_digit()))
        {
            let start = i;
            while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '.') {
                i += 1;
            }
            let text: String = chars[start..i].iter().collect();
            out.push(Tok::Num(
                text.parse()
                    .map_err(|_| format!("'{}' isn't a number", text))?,
            ));
        } else if c.is_ascii_alphabetic() || c == '_' {
            let start = i;
            while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
            out.push(Tok::Ident(chars[start..i].iter().collect()));
        } else if c == '[' {
            let end = chars[i + 1..]
                .iter()
                .position(|&c| c == ']')
                .ok_or("A '[' has no matching ']'")?;
            out.push(Tok::Bracket(
                chars[i + 1..i + 1 + end]
                    .iter()
                    .collect::<String>()
                    .trim()
                    .to_string(),
            ));
            i += end + 2;
        } else if "+-*/(),".contains(c) {
            out.push(Tok::Op(c));
            i += 1;
        } else {
            return Err(format!("'{}' can't be used in a formula", c));
        }
    }
    Ok(out)
}

struct Parser<'a> {
    toks: Vec<Tok>,
    pos: usize,
    /// Resolves a key or bracketed name to a column key
    resolve: &'a dyn Fn(&str, bool) -> Result<String, String>,
}

impl Parser<'_> {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.pos)
    }
    fn eat(&mut self, op: char) -> bool {
        if self.peek() == Some(&Tok::Op(op)) {
            self.pos += 1;
            true
        } else {
            false
        }
    }
    fn expr(&mut self) -> Result<Expr, String> {
        let mut left = self.term()?;
        loop {
            let op = match self.peek() {
                Some(Tok::Op(c @ ('+' | '-'))) => *c,
                _ => return Ok(left),
            };
            self.pos += 1;
            left = Expr::Bin(op, Box::new(left), Box::new(self.term()?));
        }
    }
    fn term(&mut self) -> Result<Expr, String> {
        let mut left = self.unary()?;
        loop {
            let op = match self.peek() {
                Some(Tok::Op(c @ ('*' | '/'))) => *c,
                _ => return Ok(left),
            };
            self.pos += 1;
            left = Expr::Bin(op, Box::new(left), Box::new(self.unary()?));
        }
    }
    fn unary(&mut self) -> Result<Expr, String> {
        if self.eat('-') {
            return Ok(Expr::Neg(Box::new(self.unary()?)));
        }
        if self.eat('+') {
            return self.unary();
        }
        self.atom()
    }
    fn atom(&mut self) -> Result<Expr, String> {
        let tok = self.peek().cloned().ok_or("The formula ends too soon")?;
        self.pos += 1;
        match tok {
            Tok::Num(n) => Ok(Expr::Num(n)),
            Tok::Bracket(name) => Ok(Expr::Col((self.resolve)(&name, true)?)),
            Tok::Ident(name) => {
                if self.eat('(') {
                    let f = name.to_lowercase();
                    if !FUNCTIONS.contains(&f.as_str()) {
                        return Err(format!(
                            "No function called '{}': use round, abs, min, max or today",
                            name
                        ));
                    }
                    let mut args = Vec::new();
                    if !self.eat(')') {
                        loop {
                            args.push(self.expr()?);
                            if self.eat(')') {
                                break;
                            }
                            if !self.eat(',') {
                                return Err(format!("Missing ')' after {}(…", f));
                            }
                        }
                    }
                    let ok = match f.as_str() {
                        "today" => args.is_empty(),
                        "abs" => args.len() == 1,
                        "round" => (1..=2).contains(&args.len()),
                        _ => !args.is_empty(),
                    };
                    if !ok {
                        return Err(format!("{}() was given the wrong number of values", f));
                    }
                    Ok(Expr::Call(f, args))
                } else {
                    Ok(Expr::Col((self.resolve)(&name, false)?))
                }
            }
            Tok::Op('(') => {
                let e = self.expr()?;
                if !self.eat(')') {
                    return Err("A '(' has no matching ')'".into());
                }
                Ok(e)
            }
            Tok::Op(c) => Err(format!("'{}' is in the wrong place", c)),
        }
    }
}

/// Parse an expression against the table's columns. Returns the tree, the
/// expression rewritten with column keys, and the keys it reads.
pub fn parse(
    expression: &str,
    fields: &[FieldDefinition],
) -> Result<(Expr, String, Vec<String>), String> {
    let expression = expression.trim();
    if expression.is_empty() {
        return Err("Write a formula, like [Quantity] * [Unit cost]".into());
    }
    if expression.len() > MAX_LEN {
        return Err(format!("Keep the formula under {} characters", MAX_LEN));
    }
    let resolve = |name: &str, bracketed: bool| -> Result<String, String> {
        let field = fields
            .iter()
            .find(|f| f.key == name)
            .or_else(|| {
                bracketed
                    .then(|| fields.iter().find(|f| f.name.eq_ignore_ascii_case(name)))
                    .flatten()
            })
            .ok_or_else(|| format!("No column called '{}'", name))?;
        if !INPUT_TYPES.contains(&field.data_type.as_str()) {
            return Err(format!(
                "'{}' isn't a number or date column, so a formula can't use it",
                field.name
            ));
        }
        Ok(field.key.clone())
    };
    let mut parser = Parser {
        toks: tokenize(expression)?,
        pos: 0,
        resolve: &resolve,
    };
    let expr = parser.expr()?;
    if parser.pos < parser.toks.len() {
        return Err(
            "Something after the end of the formula doesn't fit; check for a missing operator"
                .into(),
        );
    }
    let mut refs = Vec::new();
    collect_refs(&expr, &mut refs);
    Ok((expr.clone(), render(&expr, 0), refs))
}

fn collect_refs(e: &Expr, out: &mut Vec<String>) {
    match e {
        Expr::Col(k) if !out.contains(k) => out.push(k.clone()),
        Expr::Neg(a) => collect_refs(a, out),
        Expr::Bin(_, a, b) => {
            collect_refs(a, out);
            collect_refs(b, out);
        }
        Expr::Call(_, args) => args.iter().for_each(|a| collect_refs(a, out)),
        _ => {}
    }
}

/// Write the tree back out with keys and only the brackets it needs.
fn render(e: &Expr, parent: u8) -> String {
    let prec = |op: char| if op == '+' || op == '-' { 1 } else { 2 };
    match e {
        Expr::Num(n) => {
            if n.fract() == 0.0 && n.abs() < 1e15 {
                format!("{}", *n as i64)
            } else {
                n.to_string()
            }
        }
        Expr::Col(k) => k.clone(),
        Expr::Neg(a) => format!("-{}", render(a, 3)),
        Expr::Bin(op, a, b) => {
            let p = prec(*op);
            let s = format!("{} {} {}", render(a, p), op, render(b, p + 1));
            if p < parent {
                format!("({})", s)
            } else {
                s
            }
        }
        Expr::Call(f, args) => format!(
            "{}({})",
            f,
            args.iter()
                .map(|a| render(a, 0))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

/// Days since 1970-01-01, so dates subtract to a number of days.
fn day_number(d: NaiveDate) -> f64 {
    (d - NaiveDate::from_ymd_opt(1970, 1, 1).unwrap()).num_days() as f64
}

/// A property as a formula input: numbers as themselves, dates as day numbers.
fn input(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::Object(o) => o.get("value").and_then(Value::as_f64),
        Value::String(s) => parse_date(s).map(day_number),
        _ => None,
    }
}

pub fn eval(e: &Expr, properties: &Value, today: NaiveDate) -> Option<f64> {
    let v = match e {
        Expr::Num(n) => *n,
        Expr::Col(k) => input(&properties[k])?,
        Expr::Neg(a) => -eval(a, properties, today)?,
        Expr::Bin(op, a, b) => {
            let (a, b) = (eval(a, properties, today)?, eval(b, properties, today)?);
            match op {
                '+' => a + b,
                '-' => a - b,
                '*' => a * b,
                _ if b == 0.0 => return None,
                _ => a / b,
            }
        }
        Expr::Call(f, args) => {
            let vals: Option<Vec<f64>> = args.iter().map(|a| eval(a, properties, today)).collect();
            let vals = vals?;
            match f.as_str() {
                "today" => day_number(today),
                "abs" => vals[0].abs(),
                "min" => vals.iter().copied().fold(f64::INFINITY, f64::min),
                "max" => vals.iter().copied().fold(f64::NEG_INFINITY, f64::max),
                _ => {
                    let places = vals.get(1).copied().unwrap_or(0.0).clamp(0.0, 10.0) as i32;
                    let m = 10f64.powi(places);
                    (vals[0] * m).round() / m
                }
            }
        }
    };
    v.is_finite().then_some(v)
}

/// A formula field's value for one record, or None (blank).
pub fn value(
    field: &FieldDefinition,
    fields: &[FieldDefinition],
    properties: &Value,
) -> Option<f64> {
    let expression = field.config["expression"].as_str()?;
    let (expr, _, _) = parse(expression, fields).ok()?;
    eval(&expr, properties, Utc::now().date_naive()).map(|v| (v * 1e6).round() / 1e6)
}

/// Every formula column's value, keyed by column, for hydrated records.
pub fn compute_all(
    fields: &[FieldDefinition],
    properties: &Value,
) -> serde_json::Map<String, Value> {
    fields
        .iter()
        .filter(|f| f.data_type == "formula")
        .map(|f| {
            let v = value(f, fields, properties);
            let out = match (v, f.config["unit"].as_str()) {
                (None, _) => Value::Null,
                (Some(n), Some(unit)) => serde_json::json!({ "value": n, "unit": unit }),
                (Some(n), None) => Value::from(n),
            };
            (f.key.clone(), out)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use uuid::Uuid;

    fn field(key: &str, name: &str, data_type: &str) -> FieldDefinition {
        FieldDefinition {
            id: Uuid::nil(),
            item_type_id: Uuid::nil(),
            name: name.into(),
            key: key.into(),
            data_type: data_type.into(),
            config: json!({}),
            is_required: false,
            display_order: 0,
        }
    }

    fn fields() -> Vec<FieldDefinition> {
        vec![
            field("qty", "Quantity", "number"),
            field("unit_cost", "Unit cost", "unit_number"),
            field("start", "Start", "date"),
            field("due", "Due date", "date"),
            field("name", "Name", "text"),
        ]
    }

    fn run(expr: &str, props: Value) -> Option<f64> {
        let (e, _, _) = parse(expr, &fields()).unwrap();
        eval(&e, &props, NaiveDate::from_ymd_opt(2027, 1, 10).unwrap())
    }

    #[test]
    fn arithmetic_names_and_keys() {
        let props = json!({ "qty": 4, "unit_cost": { "value": 2.5, "unit": "GBP" } });
        assert_eq!(run("[Quantity] * [Unit cost]", props.clone()), Some(10.0));
        assert_eq!(run("qty * unit_cost + 1", props.clone()), Some(11.0));
        assert_eq!(run("qty * (unit_cost + 1)", props.clone()), Some(14.0));
        assert_eq!(run("-qty / 8", props.clone()), Some(-0.5));
        assert_eq!(run("round(10 / 3, 2)", props.clone()), Some(3.33));
        assert_eq!(run("max(qty, 9, unit_cost)", props.clone()), Some(9.0));
        assert_eq!(run("qty / 0", props.clone()), None);
        assert_eq!(run("qty + [Due date]", props), None);
    }

    #[test]
    fn dates_are_days() {
        let props = json!({ "start": "2027-01-01", "due": "2027-01-31" });
        assert_eq!(run("[Due date] - [Start]", props.clone()), Some(30.0));
        assert_eq!(run("due - today()", props), Some(21.0));
    }

    #[test]
    fn rewrites_with_keys_and_lists_refs() {
        let (_, text, refs) = parse("[quantity]*([Unit cost]+2)", &fields()).unwrap();
        assert_eq!(text, "qty * (unit_cost + 2)");
        assert_eq!(refs, ["qty", "unit_cost"]);
    }

    #[test]
    fn explains_mistakes() {
        for (expr, want) in [
            ("", "Write a formula"),
            ("[Nope] + 1", "No column called 'Nope'"),
            ("[Name] * 2", "isn't a number or date column"),
            ("qty +", "ends too soon"),
            ("qty qty", "doesn't fit"),
            ("sqrt(qty)", "No function called"),
            ("(qty + 1", "no matching ')'"),
            ("qty % 2", "'%' can't be used"),
        ] {
            let err = parse(expr, &fields()).unwrap_err();
            assert!(err.contains(want), "{expr}: {err}");
        }
    }
}
