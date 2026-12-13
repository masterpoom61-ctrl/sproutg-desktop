//! The shell owns the local timezone. Only the affected day crosses Node-API.
use crate::values::{clean, first, number};
use serde_json::{json, Value as V};
fn norm(value: &str) -> String {
    value
        .replace('\u{feff}', " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}
fn action(p: &V) -> String {
    norm(&first(p, &["action", "event", "kind"]))
}
fn page(p: &V) -> String {
    clean(&p["page"]).to_ascii_uppercase()
}
fn group(p: &V) -> String {
    norm(&clean(&p["group"]))
}

pub fn key(p: &V) -> String {
    let explicit = first(p, &["dedupeKey", "eventId"]);
    if !explicit.is_empty() {
        return explicit;
    }
    [
        page(p),
        group(p),
        clean(&p["col"]).to_uppercase(),
        clean(&p["row"]),
        action(p),
        norm(&first(p, &["profile", "account", "accountId", "profileId"])),
        norm(&first(p, &["date", "day"])),
    ]
    .join("|")
}
fn numeric(v: &V) -> f64 {
    v.as_f64()
        .or_else(|| v.as_str()?.trim().parse().ok())
        .filter(|n| n.is_finite())
        .unwrap_or_default()
}
fn delta(p: &V, prior: &V, modern: bool) -> (String, f64, f64, Option<String>) {
    let custom = first(p, &["workType", "key"]);
    let custom = if custom.is_empty() {
        String::from("custom")
    } else {
        custom
    };
    if p["kind"] == "extra-work"
        || !clean(&p["workType"]).is_empty()
        || p.get("deltaClicks").is_some()
    {
        return (
            custom,
            numeric(p.get("deltaPoints").unwrap_or(&p["delta"])),
            numeric(p.get("deltaClicks").unwrap_or(&p["count"])),
            None,
        );
    }
    if p["delta"].is_number() && numeric(&p["delta"]) != 0.0 {
        return (custom, numeric(&p["delta"]), 0., None);
    }
    let old = clean(p.get("oldValue").unwrap_or(prior)).replace('\u{a0}', " ");
    let next = clean(
        p.get("newValue")
            .filter(|v| !v.is_null())
            .unwrap_or(&p["value"]),
    )
    .replace('\u{a0}', " ");
    let (page, g, a) = (page(p), group(p), action(p));
    let appeal = a.contains("апел") && ["готов", "done", "complete"].iter().any(|k| a.contains(k));
    let mcc = page == "MCC";
    let account = mcc && g.contains("аккаунт") && g.contains("mcc");
    let classify = |raw: &str| {
        let v = norm(raw);
        let plus = v == "+";
        let tight = v.replace(' ', "");
        if page == "O1" {
            if g.contains("аккаунт")
                && ["номерс1", "номерс2", "номерc1", "номерc2"]
                    .iter()
                    .any(|s| tight.contains(s))
            {
                return ("Аккаунт (O1)", 60, 1);
            }
            if plus {
                if g.contains("ads") && g.contains("видео") {
                    return ("Ads Видео (O1)", 25, 1);
                }
                if g.contains("платеж") {
                    return ("Платежка (O1)", 50, 1);
                }
                if g.contains("речек") {
                    return ("Речек (O1)", 10, 1);
                }
                if g == "рк" || g.contains(" рк") || g.contains("рк ") {
                    return ("РК (O1)", 20, 1);
                }
            }
        } else if mcc {
            if account {
                let bucket = "Аккаунт MCC (MCC)";
                if plus {
                    return (bucket, if modern { 80 } else { 100 }, 1);
                }
                if v == "вышел" {
                    return (bucket, 50, 1);
                }
                if tight == "вышел/невышел" || v == "не вышел" {
                    return (bucket, 25, 1);
                }
            }
            if plus && g.contains("речек") {
                return ("Речек (MCC)", 10, 1);
            }
        } else {
            return ("", 0, 0);
        }
        if g.contains("вериф") {
            let bucket = "Верификации (O1+MCC)";
            if v == "успешно" {
                return (bucket, if modern { 40 } else { 50 }, 1);
            }
            if v == "отказ" {
                return if modern {
                    (bucket, 0, 0)
                } else {
                    (bucket, 10, 1)
                };
            }
        }
        if (plus && g.contains("апел")) || appeal {
            return (
                if mcc {
                    "Апелляции MCC"
                } else {
                    "Апелляции O1"
                },
                25,
                1,
            );
        }
        if plus && g.contains("мини") {
            return ("Мини (O1+MCC)", 25, 1);
        }
        ("", 0, 0)
    };
    let (t, p1, c1): (&str, i32, i32) = classify(&next);
    let (before, p0, c0) = classify(&old);
    let (points, mut clicks) = if account && old == "+" && norm(&next) == "вышел" {
        (p1, c1)
    } else {
        (p1 - p0, c1 - c0)
    };
    if clicks == 0 && points != 0 && c1 > 0 && c0 > 0 {
        clicks = points.signum()
    }
    let kind = if !t.is_empty() {
        t.to_owned()
    } else if !before.is_empty() {
        before.to_owned()
    } else {
        custom
    };
    (kind, points.into(), clicks.into(), Some(next))
}
fn add(obj: &mut V, key: &str, amount: f64) {
    if !obj.is_object() {
        *obj = json!({})
    }
    obj[key] = json!(numeric(&obj[key]) + amount);
}
fn work(target: &mut V, bucket: &str, clicks: f64) {
    add(target, "total", clicks);
    add(&mut target["byType"], bucket, clicks);
}
pub fn apply(input: &V) -> V {
    let p = &input["payload"];
    let (kind, points, clicks, value) = delta(
        p,
        &input["previous"],
        clean(&input["day"]).as_str() >= "2026-06-01",
    );
    if clicks == 0. && points == 0. {
        return json!({"value":value});
    }
    let mut daily = input["daily"].clone();
    let mut activity = input["work"].clone();
    let slot = number(&input["slot"]).unwrap_or(0).min(71).to_string();
    add(&mut daily, "total", points);
    add(&mut daily["byKey"], &kind, points);
    work(&mut activity, &kind, clicks);
    if !activity["slots"].is_object() {
        activity["slots"] = json!({})
    }
    work(&mut activity["slots"][&slot], &kind, clicks);
    json!({"value":value,"daily":daily,"work":activity,"delta":points,"clicks":clicks,"type":kind})
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn history() {
        let mut p = json!({"page":"MCC","group":"Аккаунт MCC","value":"+"});
        assert_eq!(delta(&p, &V::Null, false).1, 100.);
        assert_eq!(delta(&p, &V::Null, true).1, 80.);
        p["value"] = json!("Вышел");
        assert_eq!(delta(&p, &json!("+"), true).1, 50.);
        assert_eq!(delta(&p, &json!("Вышел"), true).1, 0.);
        p["group"] = json!("Верификация");
        p["value"] = json!("Успешно");
        assert_eq!(delta(&p, &json!("Отказ"), true).1, 40.);
        assert_eq!(delta(&p, &json!("Отказ"), false).2, 1.);
    }
    #[test]
    fn keys_and_day() {
        let event = json!({"page":"o1","group":" Ads   Видео ","col":"az","row":4,"value":"+"});
        assert_eq!(key(&event), "O1|ads видео|AZ|4|||");
        let d = apply(&json!({"payload":event,"day":"2026-12-13","slot":17}));
        assert_eq!(d["daily"]["byKey"]["Ads Видео (O1)"].as_f64(), Some(25.));
        assert_eq!(d["work"]["slots"]["17"]["total"].as_f64(), Some(1.));
    }
}
