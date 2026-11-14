//! The text a person types for a command's arguments, and the same text a contract's payload is
//! shown in, so a payload read off a contract can be copied into a form and submitted again.
//!
//! One field per line, `name = value`. A blank line and a line starting `#` are skipped. A value
//! is one of:
//!
//! - `true` or `false`, a bool
//! - an integer, optionally negative, an `i64`
//! - `@` and an integer, a timestamp in microseconds since the Unix epoch
//! - `"…"`, a string, where `\"`, `\\` and `\n` escape
//! - `[v, v, …]`, a list of values
//! - anything else, taken as a string as written, so a party id or a contract id needs no quotes
//!
//! A string that would read as another kind, such as `"42"` or `"true"`, needs its quotes, and
//! [`format_scalar`] writes them.

use altcanton_model::fieldmap::{FieldMap, Scalar};
use std::collections::BTreeMap;

/// Parse the whole text into a field map, naming the line of the first fault.
pub fn parse_fields(text: &str) -> Result<FieldMap, String> {
    let mut fields = BTreeMap::new();
    for (n, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let at = |e: String| format!("line {}: {e}", n + 1);
        let (name, value) = line.split_once('=').ok_or_else(|| at("expected `name = value`".into()))?;
        let name = name.trim();
        // The two leaf-name rules the wire enforces, and the guest boundary's third: refusing
        // here names the line, where the participant's refusal would name only the request.
        if name.is_empty() {
            return Err(at("a field needs a name".into()));
        }
        if name.contains('.') {
            return Err(at(format!("`{name}`: a field name cannot hold a dot")));
        }
        let scalar = parse_value(value.trim()).map_err(at)?;
        if fields.insert(name.to_string(), scalar).is_some() {
            return Err(at(format!("`{name}` is given twice")));
        }
    }
    Ok(FieldMap(fields))
}

/// Parse one value.
pub fn parse_value(s: &str) -> Result<Scalar, String> {
    let mut p = Parser { s: s.as_bytes(), i: 0 };
    let v = p.value()?;
    p.skip_ws();
    if p.i != p.s.len() {
        return Err(format!("unexpected `{}` after the value", &s[p.i..]));
    }
    Ok(v)
}

struct Parser<'a> {
    s: &'a [u8],
    i: usize,
}

impl Parser<'_> {
    fn skip_ws(&mut self) {
        while self.i < self.s.len() && self.s[self.i].is_ascii_whitespace() { self.i += 1; }
    }

    fn value(&mut self) -> Result<Scalar, String> {
        self.skip_ws();
        match self.s.get(self.i) {
            None => Err("a value is missing".into()),
            Some(b'"') => self.quoted().map(Scalar::Str),
            Some(b'[') => self.list(),
            Some(_) => self.bare(),
        }
    }

    fn quoted(&mut self) -> Result<String, String> {
        self.i += 1;
        let mut out = Vec::new();
        loop {
            match self.s.get(self.i) {
                None => return Err("a string is not closed".into()),
                Some(b'"') => { self.i += 1; break; }
                Some(b'\\') => {
                    match self.s.get(self.i + 1) {
                        Some(&c @ (b'"' | b'\\')) => out.push(c),
                        Some(b'n') => out.push(b'\n'),
                        _ => return Err("only `\\\"`, `\\\\` and `\\n` escape in a string".into()),
                    }
                    self.i += 2;
                }
                Some(&c) => { out.push(c); self.i += 1; }
            }
        }
        String::from_utf8(out).map_err(|e| e.to_string())
    }

    fn list(&mut self) -> Result<Scalar, String> {
        self.i += 1;
        let mut items = Vec::new();
        self.skip_ws();
        if self.s.get(self.i) == Some(&b']') {
            self.i += 1;
            return Ok(Scalar::List(items));
        }
        loop {
            items.push(self.value()?);
            self.skip_ws();
            match self.s.get(self.i) {
                Some(b',') => self.i += 1,
                Some(b']') => { self.i += 1; return Ok(Scalar::List(items)); }
                _ => return Err("a list needs `,` between items and `]` at its end".into()),
            }
        }
    }

    /// Up to the next `,` or `]` inside a list, or to the end of the line outside one.
    fn bare(&mut self) -> Result<Scalar, String> {
        let start = self.i;
        while self.i < self.s.len() && !matches!(self.s[self.i], b',' | b']') { self.i += 1; }
        let word = std::str::from_utf8(&self.s[start..self.i]).map_err(|e| e.to_string())?.trim_end();
        Ok(match word {
            "true" => Scalar::Bool(true),
            "false" => Scalar::Bool(false),
            w if w.starts_with('@') => Scalar::Timestamp(
                w[1..].parse().map_err(|_| format!("`{w}`: a timestamp is `@` and microseconds"))?),
            w if is_integer(w) => Scalar::Int(w.parse().map_err(|_| format!("`{w}` does not fit in an i64"))?),
            w => Scalar::Str(w.to_string()),
        })
    }
}

fn is_integer(w: &str) -> bool {
    let digits = w.strip_prefix('-').unwrap_or(w);
    !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())
}

/// Write a value so that [`parse_value`] reads it back as the same value.
pub fn format_scalar(s: &Scalar) -> String {
    match s {
        Scalar::Int(i) => i.to_string(),
        Scalar::Bool(b) => b.to_string(),
        Scalar::Timestamp(t) => format!("@{t}"),
        Scalar::List(items) => format!("[{}]", items.iter().map(format_scalar).collect::<Vec<_>>().join(", ")),
        Scalar::Str(s) => {
            // Bare only when the bare reading gives this very string back.
            let bare_safe = !s.is_empty()
                && s.trim() == s
                && !s.contains([',', ']', '"', '\n'])
                && !s.starts_with(['[', '#'])
                && matches!(parse_value(s), Ok(Scalar::Str(ref t)) if t == s);
            if bare_safe { s.clone() } else { format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n")) }
        }
    }
}

/// A whole field map, one `name = value` line per field.
pub fn format_fields(fm: &FieldMap) -> String {
    fm.0.iter().map(|(k, v)| format!("{k} = {}", format_scalar(v))).collect::<Vec<_>>().join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &str) -> Scalar { Scalar::Str(v.into()) }

    #[test]
    fn every_kind_parses() {
        let fm = parse_fields(
            "# a comment\n\
             count = -42\n\
             paid = true\n\
             at = @1700000000000000\n\
             owner = alice::1220ab\n\
             note = \"say \\\"hi\\\" \\\\ bye\"\n\
             digits = \"42\"\n\
             \n\
             tags = [x, \"y, z\", [1, false], []]\n",
        ).unwrap();
        assert_eq!(fm.0["count"], Scalar::Int(-42));
        assert_eq!(fm.0["paid"], Scalar::Bool(true));
        assert_eq!(fm.0["at"], Scalar::Timestamp(1_700_000_000_000_000));
        assert_eq!(fm.0["owner"], s("alice::1220ab"));
        assert_eq!(fm.0["note"], s("say \"hi\" \\ bye"));
        assert_eq!(fm.0["digits"], s("42"));
        assert_eq!(fm.0["tags"], Scalar::List(vec![
            s("x"), s("y, z"), Scalar::List(vec![Scalar::Int(1), Scalar::Bool(false)]), Scalar::List(vec![]),
        ]));
        assert_eq!(fm.0.len(), 7);
    }

    #[test]
    fn faults_name_their_line() {
        assert_eq!(parse_fields("a = 1\nb").unwrap_err(), "line 2: expected `name = value`");
        assert_eq!(parse_fields(" = 1").unwrap_err(), "line 1: a field needs a name");
        assert!(parse_fields("a.b = 1").unwrap_err().contains("dot"));
        assert_eq!(parse_fields("a = 1\na = 2").unwrap_err(), "line 2: `a` is given twice");
        assert!(parse_fields("a = \"open").unwrap_err().contains("not closed"));
        assert!(parse_fields("a = [1, 2").unwrap_err().contains("list"));
        assert!(parse_fields("a = \"x\" y").unwrap_err().contains("after the value"));
        assert!(parse_fields("a = 99999999999999999999").unwrap_err().contains("i64"));
        assert!(parse_fields("a = @soon").unwrap_err().contains("timestamp"));
        assert!(parse_fields("a =").unwrap_err().contains("missing"));
    }

    /// The display is the input: every value a payload can hold reads back as itself. The strings
    /// are the ones a bare reading would change.
    #[test]
    fn format_reads_back_as_itself() {
        let values = vec![
            Scalar::Int(i64::MIN), Scalar::Bool(false), Scalar::Timestamp(-5),
            s("alice::1220ab"), s("42"), s("-7"), s("true"), s("@3"), s(""), s(" padded "),
            s("a, b"), s("[x]"), s("#tag"), s("q\"uo\\te"), s("two\nlines"),
            Scalar::List(vec![s("x"), s("1"), Scalar::List(vec![])]),
        ];
        for v in values {
            let text = format_scalar(&v);
            assert_eq!(parse_value(&text), Ok(v.clone()), "{text}");
        }
        let fm = parse_fields("b = [1, two]\na = \"3\"").unwrap();
        assert_eq!(parse_fields(&format_fields(&fm)).unwrap(), fm);
    }
}
