//! Golden values for regression checks: a flat JSON object of metric name to number
//! (or `null` while no value has been recorded). All metrics are lower-is-better.
//!
//! Set `SEEDPIPE_SIM_BLESS=1` to (re)write the files from the current run.

use std::collections::BTreeMap;
use std::path::Path;

use crate::report::json_escape;

pub type Values = BTreeMap<String, Option<f64>>;

/// Parse `{"key": number|null, ...}`.
pub fn parse(s: &str) -> Result<Values, String> {
    let b = s.as_bytes();
    let mut i = 0;
    let ws = |i: &mut usize| {
        while *i < b.len() && (b[*i] as char).is_ascii_whitespace() {
            *i += 1;
        }
    };
    let mut out = Values::new();
    ws(&mut i);
    if b.get(i) != Some(&b'{') {
        return Err("expected '{'".into());
    }
    i += 1;
    loop {
        ws(&mut i);
        match b.get(i) {
            Some(b'}') => {
                i += 1;
                break;
            }
            Some(b'"') => {}
            _ => return Err(format!("expected key or '}}' at byte {i}")),
        }
        i += 1;
        let mut key = String::new();
        loop {
            match b.get(i) {
                None => return Err("unterminated string".into()),
                Some(b'"') => {
                    i += 1;
                    break;
                }
                Some(b'\\') => {
                    match b.get(i + 1) {
                        Some(b'"') => key.push('"'),
                        Some(b'\\') => key.push('\\'),
                        Some(b'n') => key.push('\n'),
                        Some(b't') => key.push('\t'),
                        _ => return Err(format!("unsupported escape at byte {i}")),
                    }
                    i += 2;
                }
                Some(_) => {
                    // Keys are ASCII metric names; copy UTF-8 through unchanged.
                    let start = i;
                    while i < b.len() && b[i] != b'"' && b[i] != b'\\' {
                        i += 1;
                    }
                    key.push_str(std::str::from_utf8(&b[start..i]).map_err(|e| e.to_string())?);
                }
            }
        }
        ws(&mut i);
        if b.get(i) != Some(&b':') {
            return Err(format!("expected ':' after key {key:?}"));
        }
        i += 1;
        ws(&mut i);
        let start = i;
        while i < b.len() && !matches!(b[i], b',' | b'}') && !(b[i] as char).is_ascii_whitespace() {
            i += 1;
        }
        let tok = std::str::from_utf8(&b[start..i]).map_err(|e| e.to_string())?;
        let v = if tok == "null" {
            None
        } else {
            Some(
                tok.parse::<f64>()
                    .map_err(|e| format!("value of {key:?}: {e}"))?,
            )
        };
        out.insert(key, v);
        ws(&mut i);
        match b.get(i) {
            Some(b',') => i += 1,
            Some(b'}') => {
                i += 1;
                break;
            }
            _ => return Err(format!("expected ',' or '}}' at byte {i}")),
        }
    }
    ws(&mut i);
    if i != b.len() {
        return Err("trailing data".into());
    }
    Ok(out)
}

pub fn render(v: &Values) -> String {
    let mut o = String::from("{\n");
    let n = v.len();
    for (k, (key, val)) in v.iter().enumerate() {
        o.push_str("  ");
        o.push_str(&json_escape(key));
        o.push_str(": ");
        match val {
            Some(x) if x.is_finite() => o.push_str(&format!("{x:.3}")),
            _ => o.push_str("null"),
        }
        if k + 1 < n {
            o.push(',');
        }
        o.push('\n');
    }
    o.push_str("}\n");
    o
}

/// Missing file = no golden values yet.
pub fn load(path: &Path) -> Result<Values, String> {
    match std::fs::read_to_string(path) {
        Ok(s) => parse(&s).map_err(|e| format!("{}: {e}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Values::new()),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

/// Absolute slack added to the relative tolerance, by metric unit.
pub fn default_slack(key: &str) -> f64 {
    if key.ends_with("_ms") {
        5.0
    } else if key.ends_with("_pct") {
        0.25
    } else if key.ends_with("_mib") {
        1.0
    } else {
        0.0
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Outcome {
    /// Metrics worse than golden × (1 + tolerance) + slack.
    pub regressions: Vec<String>,
    /// Metrics with no recorded golden value.
    pub missing: Vec<String>,
    /// Metrics clearly better than golden (consider blessing).
    pub improvements: Vec<String>,
}

pub fn compare(golden: &Values, metrics: &[(String, f64)], tolerance: f64) -> Outcome {
    let mut o = Outcome::default();
    for (k, v) in metrics {
        match golden.get(k).copied().flatten() {
            None => o.missing.push(k.clone()),
            Some(g) => {
                let slack = default_slack(k);
                if *v > g * (1.0 + tolerance) + slack {
                    o.regressions.push(format!(
                        "{k}: {v:.3} vs golden {g:.3} (> +{:.0}%)",
                        tolerance * 100.0
                    ));
                } else if *v < g * (1.0 - tolerance) - slack {
                    o.improvements.push(format!("{k}: {v:.3} vs golden {g:.3}"));
                }
            }
        }
    }
    o
}

pub fn bless_requested() -> bool {
    std::env::var("SEEDPIPE_SIM_BLESS").is_ok_and(|v| !v.is_empty() && v != "0")
}

/// Compare against the golden file, or rewrite it when blessing is requested.
pub fn check(path: &Path, metrics: &[(String, f64)], tolerance: f64) -> Result<Outcome, String> {
    if bless_requested() {
        let v: Values = metrics.iter().map(|(k, x)| (k.clone(), Some(*x))).collect();
        std::fs::write(path, render(&v)).map_err(|e| format!("{}: {e}", path.display()))?;
        return Ok(Outcome::default());
    }
    Ok(compare(&load(path)?, metrics, tolerance))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip() {
        let mut v = Values::new();
        v.insert("seek_p50_ms".into(), Some(120.5));
        v.insert("dup_pct".into(), None);
        v.insert("x\"y".into(), Some(-1e-3));
        let s = render(&v);
        let back = parse(&s).unwrap_or_else(|e| panic!("{e}: {s}"));
        assert_eq!(back.get("seek_p50_ms"), Some(&Some(120.5)));
        assert_eq!(back.get("dup_pct"), Some(&None));
        assert_eq!(back.get("x\"y"), Some(&Some(-0.001)));
        assert_eq!(parse("{}").map(|v| v.len()), Ok(0));
        assert_eq!(
            parse(" { \"a\" : 1 , \"b\":2e2}\n").map(|v| v.get("b").copied().flatten()),
            Ok(Some(200.0))
        );
        assert!(parse("{\"a\": }").is_err());
        assert!(parse("{\"a\": 1").is_err());
        assert!(parse("[1]").is_err());
    }

    #[test]
    fn compare_tolerance_and_slack() {
        let g = parse("{\"seek_p50_ms\": 100, \"dup_pct\": 0, \"new\": null}")
            .unwrap_or_else(|e| panic!("{e}"));
        let m = vec![
            ("seek_p50_ms".to_string(), 114.0),
            ("dup_pct".to_string(), 0.2),
            ("new".to_string(), 1.0),
        ];
        let o = compare(&g, &m, 0.10);
        assert!(o.regressions.is_empty(), "{o:?}");
        assert_eq!(o.missing, vec!["new".to_string()]);
        let m = vec![
            ("seek_p50_ms".to_string(), 116.0),
            ("dup_pct".to_string(), 0.3),
        ];
        assert_eq!(compare(&g, &m, 0.10).regressions.len(), 2);
        let m = vec![("seek_p50_ms".to_string(), 80.0)];
        assert_eq!(compare(&g, &m, 0.10).improvements.len(), 1);
    }
}
