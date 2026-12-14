//! GitHub Releases is shared with the last Electron client. Pin the repository,
// stable version, asset name, API digest, manifest digest and size before launch.
use crate::{now, s, secrets, ui, Desktop, Res, V, VERSION};
use base64::{engine::general_purpose::STANDARD, Engine};
use semver::Version;
use serde_json::json;
use sha2::{Digest, Sha256, Sha512};
use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::Mutex,
    time::Duration,
};
use tauri::{AppHandle, Manager};

const REPO: &str = "masterpoom61-ctrl/sproutg-desktop";
const LIMIT: u64 = 300 * 1024 * 1024;
#[derive(Clone, Debug)]
struct Asset {
    url: String,
    digest: String,
    size: u64,
}
#[derive(Clone, Debug)]
struct Release {
    version: Version,
    file: Asset,
    manifest: Asset,
    date: String,
}
impl Release {
    fn parse(raw: &V) -> Option<Self> {
        if raw["draft"] != false || raw["prerelease"] != false {
            return None;
        }
        let tag = s(&raw["tag_name"]);
        let version = Version::parse(tag.strip_prefix('v')?).ok()?;
        if !version.pre.is_empty() || !version.build.is_empty() {
            return None;
        }
        let asset = |name: &str| -> Option<Asset> {
            let targets: Vec<_> = raw["assets"]
                .as_array()?
                .iter()
                .filter(|x| x["name"] == name)
                .collect();
            if targets.len() != 1 {
                return None;
            }
            let item = targets[0];
            let url = format!("https://github.com/{REPO}/releases/download/{tag}/{name}");
            let digest = s(&item["digest"]).strip_prefix("sha256:")?;
            let size = item["size"].as_u64()?;
            if !digest.bytes().all(|b| b.is_ascii_hexdigit())
                || digest.len() != 64
                || item["browser_download_url"] != url
                || !(1..=LIMIT).contains(&size)
            {
                return None;
            }
            Some(Asset {
                url,
                digest: digest.to_ascii_lowercase(),
                size,
            })
        };
        let file = asset(&format!("SproutG-Setup-{version}.exe"))?;
        let manifest = asset("latest.yml")?;
        if manifest.size > 32768 {
            return None;
        }
        Some(Self {
            version,
            file,
            manifest,
            date: s(&raw["published_at"]).into(),
        })
    }
    fn name(&self) -> String {
        format!("SproutG-Setup-{}.exe", self.version)
    }
    fn manifest_hash(&self, bytes: &[u8]) -> Res<String> {
        if bytes.len() as u64 != self.manifest.size
            || format!("{:x}", Sha256::digest(bytes)) != self.manifest.digest
        {
            return Err("Контрольная сумма latest.yml не совпала.".into());
        }
        let yml = std::str::from_utf8(bytes).map_err(|e| e.to_string())?;
        let field = |k: &str| {
            yml.lines()
                .find_map(|line| line.strip_prefix(k))
                .unwrap_or("")
                .trim()
        };
        if field("version:") != self.version.to_string()
            || field("path:") != self.name()
            || STANDARD
                .decode(field("sha512:"))
                .map_or(true, |v| v.len() != 64)
        {
            return Err("Манифест обновления не соответствует версии".into());
        }
        Ok(field("sha512:").to_owned())
    }
    fn verify(&self, path: &Path, sha: &str) -> Res<()> {
        let mut f = std::fs::File::open(path).map_err(|e| e.to_string())?;
        let mut a = Sha256::new();
        let mut b = Sha512::new();
        let mut buf = vec![0; 65536];
        let mut len = 0u64;
        loop {
            let n = f.read(&mut buf).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            len += n as u64;
            a.update(&buf[..n]);
            b.update(&buf[..n]);
        }
        if len != self.file.size
            || format!("{:x}", a.finalize()) != self.file.digest
            || STANDARD.encode(b.finalize()) != sha
        {
            return Err("Не совпали размер или контрольные суммы установщика.".into());
        }
        Ok(())
    }
}
#[derive(Default)]
pub struct Updater {
    running: tokio::sync::Mutex<()>,
    state: Mutex<V>,
    available: Mutex<Option<Release>>,
    previous: Mutex<Option<Release>>,
    staged: Mutex<Option<(Release, PathBuf, String)>>,
}
fn client() -> Res<reqwest::Client> {
    reqwest::Client::builder()
        .user_agent(format!("SproutG/{VERSION}"))
        .https_only(true)
        .connect_timeout(Duration::from_secs(12))
        .timeout(Duration::from_secs(1200))
        .redirect(reqwest::redirect::Policy::custom(|a| {
            if a.previous().len() < 6
                && a.url().scheme() == "https"
                && matches!(
                    a.url().host_str(),
                    Some(
                        "github.com"
                            | "release-assets.githubusercontent.com"
                            | "objects.githubusercontent.com"
                            | "api.github.com"
                    )
                )
            {
                a.follow()
            } else {
                a.stop()
            }
        }))
        .build()
        .map_err(|e| e.to_string())
}
async fn find(previous: bool) -> Res<Option<Release>> {
    let route = if previous { "?per_page=20" } else { "/latest" };
    let raw = client()?
        .get(format!(
            "https://api.github.com/repos/{REPO}/releases{route}"
        ))
        .timeout(Duration::from_secs(20))
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|e| e.to_string())?
        .json::<V>()
        .await
        .map_err(|e| e.to_string())?;
    let here = Version::parse(VERSION).unwrap();
    if previous {
        return Ok(raw
            .as_array()
            .ok_or("Нет списка версий")?
            .iter()
            .filter_map(Release::parse)
            .filter(|r| r.version < here)
            .max_by_key(|r| r.version.clone()));
    }
    let release =
        Release::parse(&raw).ok_or("На GitHub не найден полный комплект файлов обновления.")?;
    Ok((release.version > here).then_some(release))
}

impl Updater {
    fn info(&self) -> V {
        let p = self.previous.lock().unwrap();
        if let Some(r) = p.as_ref() {
            json!({"available":true,"version":r.version.to_string(),"name":r.name(),"size":r.file.size,"publishedAt":r.date})
        } else {
            json!({"available":false})
        }
    }
    fn state(&self) -> V {
        let v = self.state.lock().unwrap().clone();
        if v.is_null() {
            json!({"status":"idle","version":VERSION,"isPackaged":true,"message":"Автоматическая проверка GitHub каждые пять минут."})
        } else {
            v
        }
    }
    fn set(&self, app: &AppHandle, mut state: V) -> V {
        state["version"] = json!(VERSION);
        state["isPackaged"] = json!(true);
        *self.state.lock().unwrap() = state.clone();
        ui::all(app, "update-state", &state);
        state
    }
    async fn fetch(&self, app: &AppHandle, r: Release, rollback: bool) -> Res<V> {
        let client = client()?;
        let file = client
            .get(&r.manifest.url)
            .timeout(Duration::from_secs(30))
            .send()
            .await
            .and_then(|r| r.error_for_status())
            .map_err(|_| "Не удалось получить latest.yml")?;
        let sha = r.manifest_hash(&file.bytes().await.map_err(|e| e.to_string())?)?;
        let dir = app
            .state::<Desktop>()
            .profile
            .lock()
            .unwrap()
            .dir
            .join("updates")
            .join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let path = dir.join(r.name());
        let temp = path.with_extension("download");
        let dl = if rollback {
            "rollback-downloading"
        } else {
            "downloading"
        };
        self.set(
            app,
            json!({"status":dl,"availableVersion":r.version.to_string()}),
        );
        let mut output = std::fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&temp)
            .map_err(|e| e.to_string())?;
        let mut download = client
            .get(&r.file.url)
            .send()
            .await
            .and_then(|r| r.error_for_status())
            .map_err(|_| "Ошибка загрузки с GitHub.")?;
        let mut n = 0u64;
        let mut posted = 0;
        while let Some(block) = download.chunk().await.map_err(|_| "Загрузка прервалась")?
        {
            n += block.len() as u64;
            if n > r.file.size {
                return Err("Неверный размер обновления".into());
            }
            output.write_all(&block).map_err(|e| e.to_string())?;
            if now().saturating_sub(posted) > 200 {
                self.set(app,json!({"status":dl,"availableVersion":r.version.to_string(),"progress":{"percent":100*n/r.file.size}}));
                posted = now();
            }
        }
        output.sync_all().map_err(|e| e.to_string())?;
        drop(output);
        r.verify(&temp, &sha)?;
        std::fs::rename(temp, &path).map_err(|e| e.to_string())?;
        *self.staged.lock().unwrap() = Some((r.clone(), path, sha));
        Ok(self.set(app,json!({"status":"downloaded","downloaded":true,"availableVersion":r.version.to_string()})))
    }
    async fn launch(&self, app: &AppHandle, rollback: bool) -> Res<V> {
        let (r, path, sha) = self
            .staged
            .lock()
            .unwrap()
            .clone()
            .ok_or("Сначала скачайте установщик.")?;
        if (r.version < Version::parse(VERSION).unwrap()) != rollback {
            return Err("Проверьте выбранную версию.".into());
        }
        r.verify(&path, &sha)?;
        ui::barrier(app, "install-update").await?;
        ui::remember(app);
        let result = (|| -> Res<()> {
            r.verify(&path, &sha)?;
            let dir = app.state::<Desktop>().profile.lock().unwrap().dir.clone();
            let backup = dir.join("backups").join(format!("{VERSION}-{}", now()));
            std::fs::create_dir_all(&backup).map_err(|e| e.to_string())?;
            for name in [
                "desktop.json",
                "sproutg-pending-writes.wal.json",
                "work-session.json",
            ] {
                let file = dir.join(name);
                if file.exists() {
                    let bytes = std::fs::read(file).map_err(|e| e.to_string())?;
                    std::fs::write(backup.join(name), &bytes).map_err(|e| e.to_string())?;
                    if std::fs::read(backup.join(name)).map_err(|e| e.to_string())? != bytes {
                        return Err("Ошибка резервной копии".into());
                    }
                }
            }
            std::process::Command::new(path)
                .args(["--updated", "--force-run"])
                .spawn()
                .map_err(|e| e.to_string())?;
            Ok(())
        })();
        if let Err(e) = result {
            ui::release(app);
            return Err(e);
        }
        app.exit(0);
        Ok(json!({"ok":true}))
    }
    async fn run(&self, app: &AppHandle, op: &str) -> Res<V> {
        match op {
            "check-for-updates" | "scheduled" => {
                if self.staged.lock().unwrap().is_some() {
                    return Ok(self.state());
                }
                if op != "scheduled" {
                    self.set(app, json!({"status":"checking"}));
                }
                let latest = find(false).await?;
                let version = latest.as_ref().map(|r| r.version.to_string());
                let new = version.is_some() && self.state()["availableVersion"] != json!(version);
                *self.available.lock().unwrap() = latest;
                if new {
                    ui::send(
                        app,
                        "main",
                        "notice",
                        &json!({"type":"update","title":"Доступно обновление SproutG","body":format!("Версия {} доступна в настройках.",version.as_deref().unwrap_or_default())}),
                    );
                }
                Ok(self.set(app,json!({"status":if version.is_some(){"available"}else{"not-available"},"availableVersion":version})))
            }
            "download-update" => {
                let r = self
                    .available
                    .lock()
                    .unwrap()
                    .clone()
                    .ok_or("Проверьте наличие обновлений")?;
                self.fetch(app, r, false).await
            }
            "install-update" => self.launch(app, false).await,
            "rollback-update" => {
                let back = self
                    .previous
                    .lock()
                    .unwrap()
                    .clone()
                    .ok_or("Предыдущая версия недоступна")?;
                if !secrets::confirm(&format!("Вернуться к версии {}? При возврате в Electron откроется прежний локальный профиль. Новые настройки Tauri сохранятся отдельно.",back.version)).await{return Ok(json!({"canceled":true}))}
                self.fetch(app, back, true).await?;
                let result = self.launch(app, true).await;
                if result.is_err() {
                    *self.staged.lock().unwrap() = None;
                }
                result
            }
            _ => Ok(self.state()),
        }
    }
    pub async fn action(&self, app: &AppHandle, op: &str) -> V {
        if app.state::<Desktop>().test || op == "get-update-state" {
            return self.state();
        }
        if op == "get-rollback-info" {
            if self.previous.lock().unwrap().is_none() {
                let old = find(true).await.unwrap_or_default();
                *self.previous.lock().unwrap() = old;
            }
            return self.info();
        }
        let Ok(_lock) = self.running.try_lock() else {
            return self.state();
        };
        match self.run(app, op).await {
            Ok(v) => v,
            Err(e) => {
                if op == "scheduled" {
                    return self.state();
                }
                let downloaded = self.staged.lock().unwrap().is_some();
                self.set(
                    app,
                    json!({"ok":false,"status":"error","error":e,"downloaded":downloaded}),
                )
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_stable_release_assets() {
        let asset = |name: &str| {
            json!({"name":name,"size":600,"digest":format!("sha256:{}","0".repeat(64)),
        "browser_download_url":format!("https://github.com/{REPO}/releases/download/v3.2.0/{name}")})
        };
        let mut r = json!({"tag_name":"v3.2.0","draft":false,"prerelease":false,"assets":[asset("SproutG-Setup-3.2.0.exe"),asset("latest.yml")]});
        assert!(Release::parse(&r).is_some());
        r["draft"] = json!(true);
        assert!(Release::parse(&r).is_none());
        r["draft"] = json!(false);
        r["assets"][0]["browser_download_url"] = json!("https://other.invalid/file.exe");
        assert!(Release::parse(&r).is_none());
    }
}
