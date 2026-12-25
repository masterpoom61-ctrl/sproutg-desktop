use crate::Identity;
use serde_json::{json, Map, Value as V};
use std::collections::HashSet;

pub(crate) fn trim(text: &str) -> &str {
    text.trim_matches(|c: char| c == '\u{feff}' || (c.is_whitespace() && c != '\u{85}'))
}
pub(crate) fn text(value: &V) -> String {
    match value {
        V::String(s) => s.clone(),
        V::Number(_) | V::Bool(_) => value.to_string(),
        _ => String::new(),
    }
}
pub(crate) fn clean(value: &V) -> String {
    trim(&text(value)).to_string()
}
pub(crate) fn first(obj: &V, keys: &[&str]) -> String {
    keys.iter()
        .map(|k| clean(&obj[*k]))
        .find(|s| !s.is_empty())
        .unwrap_or_default()
}
pub(crate) fn list(obj: &V) -> &[V] {
    obj.as_array().map(Vec::as_slice).unwrap_or_default()
}
pub(crate) fn number(value: &V) -> Option<u64> {
    let n = match value {
        V::Number(num) => num.as_f64()?,
        V::String(s) => trim(s).parse().ok()?,
        _ => return None,
    };
    (n.fract() == 0. && (0.0..=9_007_199_254_740_991.).contains(&n)).then_some(n as u64)
}

fn column(value: &str) -> Option<String> {
    let col = trim(value).to_ascii_uppercase();
    ((1..=3).contains(&col.len()) && col.bytes().all(|c| c.is_ascii_uppercase())).then_some(col)
}

pub(crate) fn updates(raw: &V) -> Option<V> {
    let mut out = Map::new();
    for (key, value) in raw.as_object()? {
        let col = column(key)?;
        if value.is_array() || value.is_object() || out.contains_key(&col) {
            return None;
        }
        out.insert(
            col,
            if value.is_null() {
                json!("")
            } else {
                value.clone()
            },
        );
    }
    Some(V::Object(out))
}

// Keep non-amount notes verbatim. Never round a non-zero third decimal.
pub fn expense(raw: &str) -> Option<String> {
    let mut s = trim(raw);
    let mut currency = "";
    for unit in ["€", "$"] {
        if let Some(prefix) = s.strip_suffix(unit) {
            currency = unit;
            s = prefix.trim_end();
            break;
        }
    }
    let negative = s.starts_with('-');
    s = s.strip_prefix(['+', '-']).unwrap_or(s);
    let (a, b) = s.split_once(['.', ',']).unwrap_or((s, ""));
    if (a.is_empty() && b.is_empty()) || !a.bytes().chain(b.bytes()).all(|x| x.is_ascii_digit()) {
        return Some(raw.to_string());
    }
    let decimals = b.trim_end_matches('0');
    if decimals.len() > 2 {
        return None;
    }
    let whole = a.trim_start_matches('0');
    let sign = if negative && !(whole.is_empty() && decimals.is_empty()) {
        "-"
    } else {
        ""
    };
    let whole = if whole.is_empty() { "0" } else { whole };
    Some(format!("{sign}{whole}.{decimals:0<2}{currency}"))
}

pub(crate) fn identity(id: &V) -> V {
    json!({"profileName":first(id,&["profileName","profile"]),"accountName":first(id,&["accountName","account"])})
}

pub(crate) fn logical_key(action: &str, id: &V) -> Option<Identity> {
    let profile = id["profileName"].as_str()?;
    if action.starts_with("mcc.") {
        Identity::mcc(profile, id["accountName"].as_str()?).ok()
    } else {
        Identity::o1(profile).ok()
    }
}

// Decode both the v2 WAL and new edits. An old operation may already have a
// server receipt, so never reformat its original values during recovery.
pub(crate) fn normalize(action: &str, raw: &V) -> Option<V> {
    let _ = raw.as_object()?;
    let row = number(&raw["row"]);
    match action {
        "pass.updateCell" => {
            let row = row.filter(|r| *r >= 1)?;
            let col = column(raw["col"].as_str()?)?;
            let expected = raw["identity"].get("expectedValue")?;
            Some(
                json!({"row":row,"col":col,"value":clean(&raw["value"]),"identity":{"expectedValue":clean(expected)}}),
            )
        }
        "pack.create" | "pack.mark" => {
            let id = raw["id"].as_str()?;
            if id.len() != 36 || !id.bytes().all(|c| c.is_ascii_hexdigit() || c == b'-') {
                return None;
            }
            if action == "pack.mark" {
                let name = clean(&raw["name"]);
                return (!name.is_empty())
                    .then(|| json!({"id":id,"name":name,"direct":raw["direct"]==true}));
            }
            let geo = raw["geo"].as_array()?;
            let repeat = number(&raw["repeat"])?;
            if !matches!(geo.len(), 6 | 8 | 10)
                || !(1..=100).contains(&repeat)
                || geo.iter().any(|v| {
                    let code = v.as_str().unwrap_or_default();
                    code.len() != 2
                        || !code.bytes().all(|c| c.is_ascii_uppercase())
                        || geo.iter().filter(|x| *x == v).count() > 2
                })
            {
                return None;
            }
            let mut payload = json!({"id":id,"geo":geo,"repeat":repeat});
            if let Some(styles) = raw["styles"].as_object() {
                for (key, value) in styles {
                    let hex = value.as_str()?;
                    if !geo.iter().any(|g| g == key)
                        || hex.len() != 7
                        || !hex.starts_with('#')
                        || !hex[1..].bytes().all(|c| c.is_ascii_hexdigit())
                    {
                        return None;
                    }
                    payload["styles"][key] = value.clone();
                }
            }
            Some(payload)
        }
        "company.addRow" => {
            let values: Vec<_> = raw["values"].as_array()?.iter().map(clean).collect();
            let digits = |s: &str| s.len() == 9 && s.bytes().all(|c| c.is_ascii_digit());
            if values.len() != 6
                || values.iter().any(String::is_empty)
                || !digits(values[4].strip_prefix("EE")?)
                || !digits(&values[5])
            {
                return None;
            }
            Some(json!({"values":values}))
        }
        "mcc.toggleProfileDeleted" => {
            let name = first(raw, &["profileName", "name"]);
            let enabled = raw["enabled"].as_bool()?;
            (!name.is_empty()).then(|| json!({"profileName":name,"enabled":enabled}))
        }
        "mcc.updateProfileName" => {
            let mut seen = HashSet::new();
            let rows: Vec<_> = list(&raw["rows"])
                .iter()
                .filter_map(number)
                .filter(|r| *r >= 2 && seen.insert(*r))
                .collect();
            let value = first(raw, &["value", "profileName"]);
            let old = clean(&raw["oldProfileName"]);
            if value.is_empty() || old.is_empty() || rows.is_empty() {
                return None;
            }
            Some(json!({"rows":rows,"value":value,"oldProfileName":old}))
        }
        _ => {
            let row = row.filter(|r| *r >= 2)?;
            let id = identity(&raw["identity"]);
            logical_key(action, &id)?;
            let mut data = raw.clone();
            match action {
                "o1.updateCells" | "mcc.updateCells" => {
                    let fields = updates(raw.get("updates").unwrap_or(&raw["cells"]))?;
                    if fields.as_object()?.is_empty() {
                        return None;
                    }
                    return Some(json!({"row":row,"updates":fields,"identity":id}));
                }
                "mcc.toggleAccountDeleted" | "o1.toggleDeleted" => {
                    raw["enabled"].as_bool()?;
                }
                "o1.setNumber" => {
                    raw["enabled"].as_bool()?;
                    let group = first(raw, &["group", "groupName"]);
                    if group.is_empty() {
                        return None;
                    }
                    data["group"] = json!(group);
                }
                "mcc.setUnderReviewBg" => {}
                _ => return None,
            }
            data["row"] = json!(row);
            data["identity"] = id;
            Some(data)
        }
    }
}

pub(crate) fn canonical(action: &str, col: &str, raw: &V) -> Option<String> {
    let value = text(raw);
    if (action == "mcc.updateCells" && col == "X") || (action == "o1.updateCells" && col == "BS") {
        return expense(&value);
    }
    let date = if action == "mcc.updateCells" {
        matches!(col, "D" | "R" | "T" | "W")
    } else {
        matches!(col, "O" | "AQ" | "BC" | "BL" | "BN" | "BQ" | "BZ" | "D")
    };
    if date {
        let s = trim(&value);
        let day = s.split(['T', ' ']).next().unwrap_or(s);
        let parts: Vec<_> = day.split(['.', '/', '-']).collect();
        if let [a, b, c] = parts.as_slice() {
            if parts
                .iter()
                .all(|p| !p.is_empty() && p.bytes().all(|x| x.is_ascii_digit()))
            {
                let (y, d) = if a.len() == 4 { (*a, *c) } else { (*c, *a) };
                let prefix = if y.len() == 2 { "20" } else { "" };
                return Some(format!("{prefix}{y}-{b:0>2}-{d:0>2}"));
            }
        }
        return Some(s.to_string());
    }
    Some(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_amount() {
        for (raw, expected) in [
            ("-0,000", "0.00"),
            (" +002.1 $", "2.10$"),
            ("-,7€", "-0.70€"),
            ("0.14000", "0.14"),
            ("n/a", "n/a"),
            ("", ""),
            ("123456789012345678.01", "123456789012345678.01"),
        ] {
            assert_eq!(expense(raw).as_deref(), Some(expected));
        }
        assert_eq!(expense("0.1401"), None)
    }
    #[test]
    fn no_ambiguous_column() {
        assert_eq!(updates(&json!({"A":1," a ":2})), None);
    }
}
