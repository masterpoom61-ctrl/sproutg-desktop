//! File exchange used by the local Octo CLI. Only handles explicit second-instance requests.
// No window is activated. Each projection starts with a fresh mcc.profile call.
use crate::{api, core_call, s, Desktop, Res, V};
use chrono::NaiveDate;
use serde_json::json;
use std::{collections::HashSet, io::Write, path::Path, time::Duration};
use tauri::{AppHandle, Manager};
use uuid::Uuid;
const COLS: [&str; 6] = ["W", "X", "Y", "Z", "U", "S"];
fn digits(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|c| c.is_ascii_digit())
}
fn number(v: &V) -> String {
    v.as_str()
        .map(|x| x.trim().to_owned())
        .unwrap_or_else(|| v.to_string())
}
fn pick<'a>(rows: &'a V, account: &str) -> Res<&'a V> {
    if !digits(account) || account.len() > 5 {
        return Err("Неверный номер аккаунта".into());
    }
    let mut found = rows
        .as_array()
        .ok_or("Нет строк MCC")?
        .iter()
        .filter(|row| number(&row["accountName"]) == account);
    let r = found.next().ok_or("Не найден аккаунт")?;
    if found.next().is_some() || r["isDeleted"] == true {
        return Err("Аккаунт удалён или неоднозначен".into());
    }
    Ok(r)
}
fn project(rows: &V, accounts: &V) -> Res<Vec<V>> {
    let accounts = accounts.as_array().ok_or("Нет списка аккаунтов")?;
    if accounts.is_empty() || accounts.len() > 100 {
        return Err("Неверное количество аккаунтов".into());
    }
    let mut seen = HashSet::new();
    accounts
        .iter()
        .map(|x| {
            let account = s(x);
            if !seen.insert(account) {
                return Err("Повтор аккаунта".into());
            }
            let row = pick(rows, account)?;
            let link = s(&row["values"]["J"]).trim();
            let name = s(&row["values"]["K"]).trim();
            let url = url::Url::parse(link).map_err(|_| "Неверная ссылка")?;
            let host = url.host_str().unwrap_or_default();
            if name.is_empty()
                || url.scheme() != "https"
                || !url.username().is_empty()
                || url.password().is_some()
                || !(matches!(host, "youtu.be" | "youtube.com") || host.ends_with(".youtube.com"))
            {
                return Err("Не удалось проверить запись".into());
            }
            Ok(json!({"account":account,"link":link,"name":name}))
        })
        .collect()
}
fn cost(v: &V) -> V {
    let x = number(v);
    core_call("expense", json!(x.trim_end_matches('$').trim()))
}
fn valid_amount(amount: &str) -> bool {
    amount.split_once('.').is_some_and(|(a, b)| {
        digits(a) && digits(b) && b.len() == 2 && (a == "0" || !a.starts_with('0'))
    })
}
fn changes(v: &V, rec: &V, today: &str, options: &V) -> Res<V> {
    if !valid_amount(s(&rec["cost"])) || rec["currency"] != "USD" {
        return Err("Нет подтверждённой суммы в USD".into());
    }
    if NaiveDate::parse_from_str(today, "%Y-%m-%d").map_or(true, |date| date.to_string() != today) {
        return Err("Неверная дата речека".into());
    }
    let mut u = json!({});
    if cost(&v["X"]) != rec["cost"] {
        u["X"] = rec["cost"].clone()
    }
    if s(&v["W"]).trim().is_empty() && !v["W"].is_number() {
        u["W"] = json!(today)
    }
    if s(&v["Z"]).trim().is_empty() && !v["Z"].is_number() {
        u["Z"] = json!("+")
    }
    if !rec["verification"].is_null() {
        let status = &rec["verification"];
        if !matches!(s(status), "QR" | "Взять в работу")
            || !options.as_array().is_some_and(|o| o.contains(status))
        {
            return Err("Статус отсутствует в списке".into());
        }
        if *status != v["U"] {
            u["U"] = status.clone()
        }
    }
    if !rec["prepay"].is_null() {
        if !matches!(
            s(&rec["prepay"]),
            "10$" | "20$" | "30$" | "40$" | "50$" | "60$" | "70$" | "80$" | "90$" | "100$"
        ) {
            return Err("Неверная сумма PrePay".into());
        }
        if rec["prepay"] != v["S"] {
            u["S"] = rec["prepay"].clone()
        }
    }
    let old = s(&v["Y"]).trim_end();
    if rec["replace"] == true && !old.to_lowercase().contains("замена видео") {
        u["Y"] = json!(if old.is_empty() {
            "Замена видео".into()
        } else {
            format!("{old}\nЗамена видео")
        })
    }
    Ok(u)
}
async fn read(app: &AppHandle, name: &str, export: bool) -> Res<V> {
    let payload = if export {
        json!({"profileName":name,"fields":["J","K"]})
    } else {
        json!({"profileName":name,"fields":COLS,"dropdowns":true})
    };
    let result = api(app, "api-call", &json!(["mcc.profile", payload])).await;
    if result["ok"] != true
        || result["data"]["profileName"] != name
        || !result["data"]["rows"].is_array()
    {
        return Err("Не удалось подтвердить профиль MCC".into());
    }
    Ok(result["data"].clone())
}
async fn process(app: &AppHandle, r: &V, export: bool) -> Res<V> {
    let name = s(&r["profile"]);
    if name.trim().is_empty() || name.chars().count() > 128 {
        return Err("Неверное имя профиля".into());
    }
    let data = read(app, name, export).await?;
    if export {
        return Ok(json!({"profile":name,"records":project(&data["rows"],&r["accounts"])?}));
    }
    let action = s(&r["action"]);
    let options = data["dropdowns"]["U"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let result = match action {
        "snapshot" => {
            let rows:Vec<_>=data["rows"].as_array().unwrap().iter().map(|row|{
                let mut values=json!({});
                for c in COLS{values[c]=if row["values"][c].is_null(){json!("")}else{row["values"][c].clone()}}
                json!({"row":row["row"],"deleted":row["isDeleted"]==true,"account":number(&row["accountName"]),"values":values})
            }).collect();
            json!({"rows":rows,"verificationOptions":options})
        }
        "save" => {
            let record = &r["record"];
            let account = s(&record["account"]);
            let id: Vec<_> = s(&record["customerId"]).split('-').collect();
            if id.len() != 3
                || !id.iter().all(|n| digits(n))
                || [id[0].len(), id[1].len(), id[2].len()] != [3, 3, 4]
            {
                return Err("Неверный аккаунт".into());
            }
            let row = pick(&data["rows"], account)?;
            let updates = changes(&row["values"], record, s(&r["today"]), &json!(options))?;
            let cols: Vec<_> = updates.as_object().unwrap().keys().cloned().collect();
            if !cols.is_empty() {
                let result = api(
                    app,
                    "api-call",
                    &json!(["mcc.updateCells",{"row":row["row"],"updates":updates,
                    "identity":{"profileName":name,"accountName":account}}]),
                )
                .await;
                if result["ok"] != true || result["data"]["superseded"] == true {
                    return Err("Сохранение не подтверждено".into());
                }
                let write = &result["data"]["writeId"];
                if result["data"]["serverConfirmed"] != true {
                    let mut done = false;
                    for _ in 0..180 {
                        let queue = app.state::<Desktop>().state();
                        if queue["writeQueue"]["confirmedWrites"]
                            .as_array()
                            .is_some_and(|a| a.iter().any(|entry| &entry["writeId"] == write))
                        {
                            done = true;
                            break;
                        }
                        tokio::time::sleep(Duration::from_millis(250)).await;
                    }
                    if !done {
                        return Err("Проверьте очередь SproutG".into());
                    }
                }
                let after = read(app, name, false).await?;
                let saved = &pick(&after["rows"], account)?["values"];
                for c in &cols {
                    let equal = match c.as_str() {
                        "X" => cost(&saved[c]) == updates[c],
                        "W" => {
                            s(&saved[c]).starts_with(s(&updates[c]))
                                || NaiveDate::parse_from_str(s(&saved[c]), "%d.%m.%Y")
                                    .is_ok_and(|d| d.to_string() == updates[c])
                        }
                        _ => saved[c] == updates[c],
                    };
                    if !equal {
                        return Err(format!("Таблица не подтвердила запись {account} / {c}"));
                    }
                }
            }
            json!({"account":account,"columns":cols,"verified":true})
        }
        _ => return Err("Неизвестный запрос".into()),
    };
    Ok(json!({"profile":name,"action":action,"result":result}))
}
fn reply(path: &Path, id: &str, value: V) -> std::io::Result<()> {
    let tmp = path.join(format!("{id}.tmp"));
    let dst = path.join(format!("{id}.response.json"));
    let mut f = std::fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&tmp)?;
    f.write_all(value.to_string().as_bytes())?;
    f.sync_all()?;
    drop(f);
    std::fs::rename(tmp, dst)
}
pub fn dispatch(app: &AppHandle, argv: &[String]) -> bool {
    for (flag, dir, export) in [
        ("--octo-recheck=", "recheck-app", false),
        ("--octo-export=", "exports", true),
    ] {
        let Some(id) = argv.iter().find_map(|arg| arg.strip_prefix(flag)) else {
            continue;
        };
        if !Uuid::parse_str(id).is_ok_and(|v| v.to_string() == id) {
            return true;
        }
        let Some(base) = std::env::var_os("LOCALAPPDATA") else {
            return true;
        };
        let path = Path::new(&base).join("SproutG-Octo").join(dir);
        let id = id.to_owned();
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            let input = path.join(format!("{id}.request.json"));
            if path.join(format!("{id}.response.json")).exists() {
                return;
            }
            let result = match crate::store::read(&input) {
                Ok(r) => process(&app, &r, export).await,
                Err(e) => Err(e),
            };
            let _ = reply(&path, &id, result.unwrap_or_else(|e| json!({"error":e})));
        });
        return true;
    }
    false
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn projection_preserves_zero_and_rejects_repeated_numbers() {
        let rows = json!([{"accountName":"06","row":4,"values":{"J":"https://youtu.be/example","K":"Demo"}}]);
        assert_eq!(project(&rows, &json!(["06"])).unwrap()[0]["account"], "06");
        assert!(project(&rows, &json!(["06", "06"])).is_err());
    }
    #[test]
    fn check_expense() {
        let rec = json!({"cost":"1.20","currency":"USD"});
        let change = changes(
            &json!({"X":"1,20 $","Z":"+"}),
            &rec,
            "2026-12-14",
            &json!([]),
        )
        .unwrap();
        assert_eq!(change, json!({"W":"2026-12-14"}))
    }
}
