//! Minimal JSON writer that reproduces Jackson's output of the Java service:
//! `float` values formatted like `Float.toString` (e.g. `2.0`, `1.2345679E7`)
//! and Jackson's default pretty printer (used by the Spring Data REST HAL
//! endpoints).

#[derive(Debug, Clone, PartialEq)]
pub enum J {
    Null,
    Bool(bool),
    /// Pre-formatted number literal.
    Num(String),
    Str(String),
    Arr(Vec<J>),
    Obj(Vec<(String, J)>),
}

impl J {
    pub fn str(s: impl Into<String>) -> J {
        J::Str(s.into())
    }
    pub fn int(i: i64) -> J {
        J::Num(i.to_string())
    }
    pub fn float(f: f32) -> J {
        J::Num(java_float(f))
    }
    pub fn obj(fields: Vec<(&str, J)>) -> J {
        J::Obj(
            fields
                .into_iter()
                .map(|(k, v)| (k.to_string(), v))
                .collect(),
        )
    }

    /// Compact serialisation (Jackson default, no whitespace).
    pub fn compact(&self) -> String {
        let mut out = String::new();
        self.write_compact(&mut out);
        out
    }

    fn write_compact(&self, out: &mut String) {
        match self {
            J::Null => out.push_str("null"),
            J::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            J::Num(n) => out.push_str(n),
            J::Str(s) => write_str(out, s),
            J::Arr(a) => {
                out.push('[');
                for (i, v) in a.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    v.write_compact(out);
                }
                out.push(']');
            }
            J::Obj(o) => {
                out.push('{');
                for (i, (k, v)) in o.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    write_str(out, k);
                    out.push(':');
                    v.write_compact(out);
                }
                out.push('}');
            }
        }
    }

    /// Jackson `DefaultPrettyPrinter` output (`"key" : value`, arrays inline
    /// with `[ a, b ]`, objects indented by two spaces).
    pub fn pretty(&self) -> String {
        let mut out = String::new();
        self.write_pretty(&mut out, 0);
        out
    }

    fn write_pretty(&self, out: &mut String, level: usize) {
        match self {
            J::Arr(a) => {
                if a.is_empty() {
                    out.push_str("[ ]");
                    return;
                }
                out.push_str("[ ");
                for (i, v) in a.iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    v.write_pretty(out, level);
                }
                out.push_str(" ]");
            }
            J::Obj(o) => {
                if o.is_empty() {
                    out.push_str("{ }");
                    return;
                }
                out.push('{');
                for (i, (k, v)) in o.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    out.push('\n');
                    indent(out, level + 1);
                    write_str(out, k);
                    out.push_str(" : ");
                    v.write_pretty(out, level + 1);
                }
                out.push('\n');
                indent(out, level);
                out.push('}');
            }
            other => other.write_compact(out),
        }
    }
}

fn indent(out: &mut String, level: usize) {
    for _ in 0..level {
        out.push_str("  ");
    }
}

fn write_str(out: &mut String, s: &str) {
    // serde_json produces RFC 8259 compliant escaping.
    out.push_str(&serde_json::to_string(s).expect("string serialisation cannot fail"));
}

/// Format an `f32` exactly like Java's `Float.toString`, which is what
/// Jackson emits for `float` fields.
pub fn java_float(f: f32) -> String {
    if f.is_nan() {
        return "NaN".into();
    }
    if f.is_infinite() {
        return if f > 0.0 { "Infinity" } else { "-Infinity" }.into();
    }
    if f == 0.0 {
        return if f.is_sign_negative() { "-0.0" } else { "0.0" }.into();
    }
    let a = f.abs();
    if (1e-3..1e7).contains(&a) {
        let s = format!("{f}");
        if s.contains('.') {
            s
        } else {
            format!("{s}.0")
        }
    } else {
        let s = format!("{f:e}");
        let (mantissa, exp) = s.split_once('e').expect("exponent format");
        let mantissa = if mantissa.contains('.') {
            mantissa.to_string()
        } else {
            format!("{mantissa}.0")
        };
        format!("{mantissa}E{exp}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn floats_like_java() {
        assert_eq!(java_float(9.99), "9.99");
        assert_eq!(java_float(2.0), "2.0");
        assert_eq!(java_float(0.0), "0.0");
        assert_eq!(java_float(12345678.9), "1.2345679E7");
        assert_eq!(java_float(1e7), "1.0E7");
        assert_eq!(java_float(0.0001), "1.0E-4");
        assert_eq!(java_float(0.001), "0.001");
        assert_eq!(java_float(-3.5), "-3.5");
        assert_eq!(java_float(18.0), "18.0");
    }

    #[test]
    fn compact_and_pretty() {
        let v = J::obj(vec![
            (
                "a",
                J::Arr(vec![
                    J::obj(vec![("x", J::int(1))]),
                    J::obj(vec![("y", J::Null)]),
                ]),
            ),
            ("b", J::str("q\"")),
            ("c", J::Arr(vec![])),
        ]);
        assert_eq!(
            v.compact(),
            r#"{"a":[{"x":1},{"y":null}],"b":"q\"","c":[]}"#
        );
        assert_eq!(
            v.pretty(),
            "{\n  \"a\" : [ {\n    \"x\" : 1\n  }, {\n    \"y\" : null\n  } ],\n  \"b\" : \"q\\\"\",\n  \"c\" : [ ]\n}"
        );
    }
}
