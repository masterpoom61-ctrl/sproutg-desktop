use crate::{core_call, now, s, Res, V};
use chrono::{Local, TimeZone, Timelike};
use serde_json::json;
use sproutg_core::wal::checksum;
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};
use uuid::Uuid;

pub fn normalize_url(raw: &str) -> Option<String> {
    let raw = raw.trim();
    let id = if raw.contains("://") {
        let u = url::Url::parse(raw).ok()?;
        if u.origin().ascii_serialization() != "https://script.google.com"
            || !u.username().is_empty()
            || u.password().is_some()
        {
            return None;
        }
        u.path()
            .trim_end_matches('/')
            .strip_prefix("/macros/s/")?
            .strip_suffix("/exec")?
            .to_owned()
    } else {
        raw.to_owned()
    };
    if !(20..=500).contains(&id.len())
        || !id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
    {
        return None;
    }
    Some(format!("https://script.google.com/macros/s/{id}/exec"))
}

pub fn atomic(path: &Path, v: &V) -> Res<()> {
    let tmp = path.with_extension(format!("{}.tmp", Uuid::new_v4()));
    let result = (|| -> std::io::Result<()> {
        let mut f = fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&tmp)?;
        f.write_all(v.to_string().as_bytes())?;
        f.sync_all()?;
        drop(f);
        fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result.map_err(|e| format!("Не удалось сохранить данные на диске. {e}"))
}
pub fn read(path: &Path) -> Res<V> {
    let data = fs::read(path).map_err(|e| e.to_string())?;
    serde_json::from_slice::<V>(&data)
        .ok()
        .filter(V::is_object)
        .ok_or_else(|| {
            format!(
                "Файл {:?} повреждён. Исходные данные сохранены.",
                path.file_name().unwrap_or_default()
            )
        })
}

pub fn defaults() -> V {
    json!({"theme":"dark-classic","zoom":1.0,"fontScale":1.0,"alwaysOnTop":false,"graphicsMode":"ultra",
       "contrastMode":false,"classicTrafficLights":false,"mccVerificationInline":true,"mccValidityInline":true,
       "statCardGlow":true,"customThemeId":"","customThemes":[]})
}
fn settings(base: &V, changes: &V) -> V {
    let mut result = defaults();
    for x in [base, changes] {
        for (k, v) in result.as_object_mut().unwrap() {
            let val = &x[k];
            if (v.is_boolean() && val.is_boolean())
                || (v.is_number() && val.is_number())
                || (v.is_string() && val.is_string())
                || (v.is_array() && val.is_array())
            {
                *v = val.clone()
            }
        }
    }
    result["zoom"] = json!(result["zoom"].as_f64().unwrap_or(1.).clamp(0.7, 1.6));
    result["fontScale"] = json!(result["fontScale"].as_f64().unwrap_or(1.).clamp(0.75, 1.45));
    if let Some(items) = result["customThemes"].as_array_mut() {
        items.truncate(24)
    }
    if result["graphicsMode"] == "lite" && result["theme"] != "light-classic" {
        result["theme"] = json!("dark-classic")
    }
    result
}

pub struct Profile {
    pub dir: PathBuf,
    pub data: V,
    pub session: String,
}
impl Profile {
    pub fn open(home: &Path) -> Res<Self> {
        let dir = home.join("tauri-v1");
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let path = dir.join("desktop.json");
        let data = if path.exists() {
            read(&path)?
        } else {
            let previous = home.join("sproutg-desktop.json");
            let cfg = home.join("sproutg.config.json");
            let old = if previous.exists() {
                read(&previous)?
            } else {
                json!({})
            };
            let fallback = if cfg.exists() { read(&cfg)? } else { json!({}) };
            let web = [&old["web"]["url"], &fallback["webUrl"], &fallback["url"]]
                .into_iter()
                .find_map(|val| normalize_url(s(val)))
                .unwrap_or_default();
            let writer = old["sheetWriterId"]
                .as_str()
                .filter(|w| !w.is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| Uuid::new_v4().to_string());
            let mut first = json!({"schema":1,"endpoint":web,"sheetWriterId":writer,"settings":settings(&old["settings"],&V::Null),
                "points":{"days":{},"workDays":{}},"statusState":{},"legacy3ds":old["mcc3dsEncrypted"].is_string()});
            for key in ["points", "statusState", "window", "ui"] {
                if old[key].is_object() {
                    first[key] = old[key].clone();
                }
            }
            if let Ok(work) = read(&home.join("work-session.json")) {
                if work["schema"] == 2 && work["endpoint"] == web && !web.is_empty() {
                    first["work"] = work;
                }
            }
            if let Some(nav) = crate::tabs::import(home, &web) {
                first["importedTabs"] = nav;
                first["importScope"] = json!(checksum(&web));
            }
            // Never mutate Electron's profile. An interrupted migration can be retried.
            crate::queue::migrate(home, &dir, &old)?;
            atomic(&path, &first)?;
            first
        };
        if data["schema"] != 1
            || !data["settings"].is_object()
            || s(&data["sheetWriterId"]).is_empty()
        {
            return Err("Не удалось проверить настройки SproutG.".into());
        }
        Ok(Self {
            dir,
            data,
            session: Uuid::new_v4().to_string(),
        })
    }
    pub fn endpoint(&self) -> String {
        s(&self.data["endpoint"]).to_owned()
    }
    pub fn scope(&self) -> String {
        let url = self.endpoint();
        if url.is_empty() {
            String::new()
        } else {
            checksum(&url)
        }
    }
    pub fn change(&mut self, update: impl FnOnce(&mut V)) -> Res<()> {
        let mut next = self.data.clone();
        update(&mut next);
        if self.data != next {
            atomic(&self.dir.join("desktop.json"), &next)?;
            self.data = next;
        }
        Ok(())
    }
    pub fn settings(&self) -> V {
        let mut v = self.data["settings"].clone();
        v["runtimeSessionId"] = json!(self.session);
        v["tabScope"] = json!(self.scope());
        v
    }
    pub fn merge(&mut self, partial: &V) -> Res<V> {
        self.change(|v| v["settings"] = settings(&v["settings"], partial))?;
        Ok(self.settings())
    }
    pub fn session_data(&self) -> V {
        let data = read(&self.dir.join("work-session.json"))
            .ok()
            .unwrap_or_else(|| self.data["work"].clone());
        if data["endpoint"] == self.data["endpoint"] {
            data["snapshot"].clone()
        } else {
            V::Null
        }
    }
    pub fn save_session(&self, snapshot: &V, scope: &str) -> Res<()> {
        if scope.is_empty() || scope != self.scope() {
            return Ok(());
        }
        let mut clean = V::Null;
        if matches!(s(&snapshot["page"]), "O1" | "MCC") && !s(&snapshot["profile"]).is_empty() {
            clean = json!({});
            for key in [
                "page",
                "profile",
                "account",
                "row",
                "scrollLeft",
                "scrollTop",
            ] {
                let v = &snapshot[key];
                if v.is_string() || v.is_number() {
                    clean[key] = v.clone()
                }
            }
        }
        atomic(
            &self.dir.join("work-session.json"),
            &json!({"schema":2,"endpoint":self.endpoint(),"snapshot":clean}),
        )
    }
    pub fn pack_activity(&mut self, event: &str, kind: &str, count: usize) -> Res<bool> {
        let digest = checksum(event);
        if count == 0 || self.data["packEvents"][&digest] == true {
            return Ok(false);
        }
        let now = Local::now();
        let day = now.format("%Y-%m-%d").to_string();
        let slot = (now.hour() * 60 + now.minute()) / 20;
        let result = core_call(
            "score",
            json!({
                "payload":{"kind":"extra-work","workType":kind,"deltaClicks":count,"deltaPoints":0},
                "day":day,"slot":slot,"work":self.data["points"]["workDays"][&day]
            }),
        );
        if !result["work"].is_object() {
            return Err("Нет данных для статистики".into());
        }
        self.change(|db| {
            db["points"]["workDays"][&day] = result["work"].clone();
            db["packEvents"][digest] = json!(true);
        })?;
        Ok(true)
    }
    pub fn score(&mut self, payload: &V) -> Res<Option<(V, V)>> {
        let ts = payload["ts"].as_u64().unwrap_or_else(now);
        let when = Local
            .timestamp_millis_opt(ts as i64)
            .single()
            .unwrap_or_else(Local::now);
        let day = when.format("%Y-%m-%d").to_string();
        let slot = (when.hour() * 60 + when.minute()) / 20;
        let key = core_call("scoreKey", payload.clone());
        let points = &self.data["points"];
        let result = core_call(
            "score",
            json!({"payload":payload,"day":day,"slot":slot,
            "daily":points["days"][&day],"work":points["workDays"][&day],
            "previous":self.data["statusState"][s(&key)]}),
        );
        self.change(|db| {
            if !result["value"].is_null() {
                db["statusState"][s(&key)] = result["value"].clone();
            }
            if result["daily"].is_object() {
                db["points"]["days"][&day] = result["daily"].clone();
                db["points"]["workDays"][&day] = result["work"].clone();
            }
        })?;
        if !result["daily"].is_object() {
            return Ok(None);
        }
        Ok(Some((
            self.data["points"].clone(),
            json!({"dayKey":day,"ts":ts,"todayTotal":result["daily"]["total"],
            "type":result["type"],"delta":result["delta"],"clicks":result["clicks"]}),
        )))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pins_apps_script_host() {
        let id = "A-bc__01234567890123456789";
        let url = normalize_url(id).unwrap();
        assert_eq!(
            normalize_url(&(url.clone() + "/?q=1#test")),
            Some(url.clone())
        );
        for invalid in [
            url.replace(".com", ".com.other"),
            url.replace("https:", "http:"),
            url.replace("/exec", "/dev"),
            url.replace("script.", "a@script."),
        ] {
            assert!(normalize_url(&invalid).is_none());
        }
    }
    #[test]
    fn pack_counts_only_confirmed_profiles_without_points() {
        let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir_all(&root).unwrap();
        let mut profile = super::Profile::open(&root).unwrap();
        let prior = profile.data["points"]["days"].clone();
        assert!(profile
            .pack_activity("create-alpha", "Заготовки O1", 32)
            .unwrap());
        assert!(!profile
            .pack_activity("create-alpha", "Заготовки O1", 32)
            .unwrap());
        drop(profile);
        let mut profile = super::Profile::open(&root).unwrap();
        assert!(!profile
            .pack_activity("create-alpha", "Заготовки O1", 32)
            .unwrap());
        assert!(profile
            .pack_activity("mark-alpha", "Заготовки Octo", 1)
            .unwrap());
        let today = chrono::Local::now().format("%Y-%m-%d").to_string();
        let work = &profile.data["points"]["workDays"][today];
        assert_eq!(work["byType"]["Заготовки O1"].as_f64(), Some(32.));
        assert_eq!(work["byType"]["Заготовки Octo"].as_f64(), Some(1.));
        assert_eq!(profile.data["points"]["days"], prior);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn preserve_profile_and_isolate_navigation() {
        let temp = std::env::temp_dir().join(Uuid::new_v4().to_string());
        fs::create_dir(&temp).unwrap();
        let orig = temp.join("sproutg-desktop.json");
        atomic(&orig,&json!({"settings":{"theme":"light-classic"},"web":{"url":"A-bc__01234567890123456789"},"sheetWriterId":"old123","points":{"days":{"old":{"total":93}},"workDays":{}}})).unwrap();
        let before = fs::read(&orig).unwrap();
        let mut p = Profile::open(&temp).unwrap();
        assert_eq!(p.settings()["theme"], "light-classic");
        assert_eq!(p.data["points"]["days"]["old"]["total"], 93);
        assert_eq!(p.data["sheetWriterId"], "old123");
        p.save_session(
            &json!({"page":"MCC","profile":"Demo","account":"06","row":"3","secret":"exclude"}),
            &p.scope(),
        )
        .unwrap();
        assert_eq!(p.session_data()["account"], "06");
        assert!(p.session_data().get("secret").is_none());
        p.change(|v| v["endpoint"] = json!("different")).unwrap();
        assert!(Profile::open(&temp).unwrap().session_data().is_null());
        assert_eq!(before, fs::read(&orig).unwrap());
        fs::remove_dir_all(&temp).unwrap();
    }
}
