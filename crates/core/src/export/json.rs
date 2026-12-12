//! Small helpers for building and printing the export: rounded numbers, objects without empty fields,
//! and a layout that stays readable without spending tokens on indentation.

use serde_json::{Map, Value};

/// A number rounded to `digits`, written without a trailing ".0"; null if not finite.
pub fn num(x: f32, digits: u32) -> Value {
    if !x.is_finite() {
        return Value::Null;
    }
    let k = 10f64.powi(digits as i32);
    let v = (x as f64 * k).round() / k;
    if v.fract() == 0.0 { Value::from(v as i64) } else { Value::from(v) }
}

#[derive(Default)]
pub struct Obj(Map<String, Value>);

impl Obj {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn set(mut self, k: &str, v: impl Into<Value>) -> Self {
        self.0.insert(k.into(), v.into());
        self
    }
    /// Left out when there is nothing to say.
    pub fn opt(self, k: &str, v: Option<impl Into<Value>>) -> Self {
        match v {
            Some(v) => self.set(k, v),
            None => self,
        }
    }
    /// Present only when true: absence means "no".
    pub fn flag(self, k: &str, v: bool) -> Self {
        if v { self.set(k, true) } else { self }
    }
    pub fn build(self) -> Value {
        Value::Object(self.0)
    }
}

/// Objects and arrays that fit a line stay on one line; longer ones open up with one-space indents,
/// unless what they hold inside is short.
pub fn print(v: &Value) -> String {
    let mut s = String::new();
    write(v, 0, &mut s);
    s.push('\n');
    s
}

const LINE: usize = 400;

fn write(v: &Value, depth: usize, out: &mut String) {
    let compact = v.to_string();
    let nested = |v: &Value| matches!(v, Value::Array(a) if !a.is_empty()) || matches!(v, Value::Object(o) if !o.is_empty());
    let open = match v {
        // a long row with a small object inside (a duel with its teammates) is still a row
        Value::Object(o) => depth < 2 || (compact.chars().count() > LINE && o.values().any(|x| nested(x) && x.to_string().chars().count() > LINE / 2)),
        Value::Array(a) => a.iter().any(nested) || (compact.chars().count() > LINE && a.iter().all(|x| x.is_string())),
        _ => false,
    };
    if !open {
        out.push_str(&compact);
        return;
    }
    let pad = " ".repeat(depth + 1);
    let (a, b) = if v.is_object() { ('{', '}') } else { ('[', ']') };
    out.push(a);
    let mut first = true;
    let mut sep = |out: &mut String| {
        if !first {
            out.push(',');
        }
        first = false;
        out.push('\n');
        out.push_str(&pad);
    };
    match v {
        Value::Object(o) => {
            for (k, x) in o {
                sep(out);
                out.push_str(&Value::from(k.as_str()).to_string());
                out.push_str(": ");
                write(x, depth + 1, out);
            }
        }
        Value::Array(items) => {
            for x in items {
                sep(out);
                write(x, depth + 1, out);
            }
        }
        _ => unreachable!(),
    }
    out.push('\n');
    out.push_str(&" ".repeat(depth));
    out.push(b);
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn numbers_are_short() {
        assert_eq!(num(0.1, 2).to_string(), "0.1");
        assert_eq!(num(23.449, 1).to_string(), "23.4");
        assert_eq!(num(5.0, 1).to_string(), "5");
        assert_eq!(num(f32::NAN, 1), Value::Null);
    }

    #[test]
    fn printed_text_parses_back() {
        let v = json!({"a": "строка с \"кавычками\"", "b": [], "c": [{"t": 1.5, "x": [1, 2]}, {"t": 2, "x": {"y": "z".repeat(500)}}], "d": {"e": null}});
        let s = print(&v);
        assert_eq!(serde_json::from_str::<Value>(&s).unwrap(), v);
        // key order is kept: the task must come first in the real file
        assert!(s.find("\"a\"").unwrap() < s.find("\"c\"").unwrap());
        assert!(s.contains("\n  {\"t\":1.5,\"x\":[1,2]}"), "{s}");
    }

    #[test]
    fn a_long_row_with_a_small_object_stays_a_row() {
        let row = json!({"text": "z".repeat(500), "mates": {"a": "Middle, 420"}});
        let s = print(&json!({"rows": [row]}));
        assert!(s.contains(&format!("\n  {row}\n")), "{s}");
    }
}
