#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod cloud;
mod octo;
mod placement;
mod proxy;
mod queue;
mod secrets;
mod store;
mod tabs;
mod updates;
mod windows;

use serde_json::{json, Value as V};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex,
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tauri::{AppHandle, Manager, WebviewWindow};
use tokio::sync::oneshot;
use windows as ui;
type Res<T> = Result<T, String>;
const VERSION: &str = env!("CARGO_PKG_VERSION");
fn s(v: &V) -> &str {
    v.as_str().unwrap_or("")
}
fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}
fn err(code: &str, message: &str) -> V {
    json!({"ok":false,"error":message,"code":code})
}
fn core_call(op: &str, data: V) -> V {
    sproutg_core::command(op, &data.to_string())
        .ok()
        .and_then(|v| serde_json::from_str(&v).ok())
        .unwrap_or(V::Null)
}

struct Desktop {
    profile: Mutex<store::Profile>,
    queue: queue::Queue,
    cloud: cloud::Cloud,
    updates: updates::Updater,
    barriers: Mutex<HashMap<String, (String, oneshot::Sender<V>)>>,
    frozen: AtomicBool,
    closing: AtomicBool,
    test: bool,
    start: AtomicBool,
    reconnect: tokio::sync::Mutex<()>,
}
impl Desktop {
    fn new(home: &std::path::Path, test: bool) -> Res<Self> {
        let mut p = store::Profile::open(home)?;
        if test {
            p.change(|data| {
                data["endpoint"] =
                    json!("https://script.google.com/macros/s/aaaaaaaaaaaaaaaaaaaaaaaa/exec")
            })?;
        }
        let queue = queue::Queue::new(queue::Book::open(
            &p.dir,
            s(&p.data["sheetWriterId"]).into(),
        )?);
        Ok(Self {
            profile: Mutex::new(p),
            queue,
            cloud: Default::default(),
            updates: Default::default(),
            barriers: Default::default(),
            frozen: false.into(),
            closing: false.into(),
            test,
            start: false.into(),
            reconnect: Default::default(),
        })
    }
    fn state(&self) -> V {
        let mut st = self.cloud.status();
        let endpoint = self.profile.lock().unwrap().endpoint();
        let compatible = self.cloud.compatible();
        let b = self.queue.book.lock().unwrap();
        st["writeQueue"] = b.info(&endpoint, s(&st["bridgeVersion"]), compatible);
        st["storageIntegrity"] = json!({"active":!b.fault.is_empty(),"message":b.fault});
        st
    }
    fn broadcast(&self, app: &AppHandle) {
        let state = self.state();
        ui::send(app, "main", "bridge-state", &state);
        ui::send(app, "pack", "bridge-state", &state);
    }
}

fn read_action(name: &str) -> bool {
    matches!(
        name,
        "pack.pending"
            | "pack.catalog"
            | "pack.read"
            | "meta.config"
            | "dropdown.maps"
            | "o1.profileByName"
            | "o1.profileByRow"
            | "o1.profilesByRows"
            | "o1.appealRow"
            | "o1.lists"
            | "o1.workLists"
            | "o1.groupDateList"
            | "o1.cleanupList"
            | "o1.proxyFields"
            | "mcc.profile"
            | "mcc.overview"
            | "mcc.verificationPools"
            | "mcc.proxyFields"
            | "apell.index"
            | "pass.lookupFios"
            | "pass.catalog"
            | "company.formMeta"
            | "company.checkDuplicate"
    )
}
fn o1_list(action: &str) -> bool {
    matches!(
        action,
        "o1.groupDateList" | "o1.workLists" | "o1.cleanupList" | "o1.lists"
    )
}

fn read_timeout(call: &V) -> u64 {
    let action = s(&call["action"]);
    if action.starts_with("pack.") || action == "mcc.profile" {
        90
    } else if o1_list(action)
        || action == "o1.profileByRow"
        || call["calls"]
            .as_array()
            .is_some_and(|calls| calls.iter().any(|c| c["action"] == "o1.profileByRow"))
    {
        60
    } else {
        30
    }
}

async fn api(app: &AppHandle, op: &str, args: &V) -> V {
    let d = app.state::<Desktop>();
    let action = s(&args[0]);
    if action.starts_with("pack.")
        && !d.cloud.status()["bridgeVersion"]
            .as_str()
            .and_then(|v| semver::Version::parse(v).ok())
            .is_some_and(|v| v >= semver::Version::new(3, 2, 1))
    {
        return err("PACK_BACKEND", "Для заготовок подключите SproutG.Web 3.2.1");
    }
    let legacy = op == "legacy-call";
    let batch = op == "api-batch";
    let mut call = if batch {
        if !args[0].as_array().is_some_and(|calls| {
            !calls.is_empty()
                && calls.len() <= 80
                && calls.iter().all(|c| read_action(s(&c["action"])))
        }) {
            return err(
                "UNSAFE_WRITE_BATCH",
                "Пакет должен содержать только запросы чтения.",
            );
        }
        json!({"type":"API_BATCH","calls":args[0]})
    } else if read_action(action) {
        json!({"type":"API_CALL","action":action,"payload":args[1]})
    } else {
        let mut result = d.queue.write(app, action, args[1].clone()).await;
        if !legacy && result["ok"] == true {
            result.as_object_mut().unwrap().remove("ok");
            return json!({"ok":true,"data":result});
        }
        return result;
    };
    let timeout = read_timeout(&call);
    let mut result = d.cloud.call(app, call.clone(), timeout, false).await;
    // Grouped profile reads retry in the renderer, where we can skip closed
    // tabs and split slow batches. Only retry standalone list reads here.
    if ["LOCK_TIMEOUT", "LOCK_BUSY"].contains(&s(&result["code"]))
        || (o1_list(action) && matches!(s(&result["code"]), "BRIDGE_TIMEOUT" | "BRIDGE_ERROR"))
    {
        tokio::time::sleep(Duration::from_millis(650)).await;
        result = d.cloud.call(app, call.take(), timeout, false).await;
    }
    if legacy && result["ok"] == true {
        let mut data = if result["data"].is_object() {
            result["data"].clone()
        } else {
            json!({"value":result["data"]})
        };
        for k in ["ok", "revisions", "ts", "version"] {
            if let Some(value) = result.get(k) {
                data[k] = value.clone()
            }
        }
        return data;
    }
    if let Some(items) = result["suggestions"].as_array_mut() {
        items.retain(V::is_string);
        items.truncate(20)
    }
    result
}
async fn connect(app: &AppHandle, operation: &str, value: &V) -> Res<V> {
    let d = app.state::<Desktop>();
    let _guard = d.reconnect.lock().await;
    let new_url = if operation == "set-web-url" {
        Some(store::normalize_url(s(value)).ok_or("Неверный URL Apps Script или ID")?)
    } else {
        None
    };
    let logout = operation == "logout";
    let reload = operation == "reload-web";
    let login = operation == "open-bridge-login";
    if login {
        if let Some(w) = app.get_webview_window("google") {
            ui::show_login(&w);
            return Ok(json!({"ok":true}));
        }
    }
    let barrier = logout || new_url.is_some() || reload;
    if barrier {
        ui::barrier(
            app,
            if logout {
                "logout"
            } else if reload {
                "reload"
            } else {
                "change-endpoint"
            },
        )
        .await?;
    }
    let result = async {
        if d.queue.book.lock().unwrap().pending() > 0 && (logout || new_url.is_some()) {
            return Err("Дождитесь сохранения изменений".to_string());
        }
        if let Some(url) = &new_url {
            d.profile
                .lock()
                .unwrap()
                .change(|db| db["endpoint"] = json!(url))?;
        }
        if let Some(w) = app.get_webview_window("google") {
            if logout {
                w.clear_all_browsing_data().map_err(|e| e.to_string())?;
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
            d.cloud.reset();
            placement::save(&w);
            w.destroy().map_err(|e| e.to_string())?;
            for _ in 0..50 {
                if app.get_webview_window("google").is_none() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        }
        d.cloud.start(app, login || new_url.is_some())?;
        if reload || new_url.is_some() || logout {
            for label in ["company", "pack", "main"] {
                if let Some(w) = app.get_webview_window(label) {
                    w.reload().map_err(|e| e.to_string())?;
                }
            }
        }
        Ok(json!({"ok":true}))
    }
    .await;
    if barrier {
        ui::release(app);
    }
    result
}
fn size(dir: &std::path::Path) -> u64 {
    let Ok(items) = std::fs::read_dir(dir) else {
        return 0;
    };
    items
        .flatten()
        .map(|item| match item.file_type() {
            Ok(t) if t.is_file() => item.metadata().map(|m| m.len()).unwrap_or(0),
            Ok(t) if t.is_dir() => size(&item.path()),
            _ => 0,
        })
        .sum()
}
async fn dispatch(w: &WebviewWindow, op: &str, args: &V) -> Res<V> {
    let app = w.app_handle();
    let d = app.state::<Desktop>();
    let label = w.label();
    let val = &args[0];
    let yes = json!({"ok":true});
    match op {
        "ui-ready" => {
            if !d.test {
                ui::show(w);
            }
            if label == "main" && !d.start.swap(true, Ordering::SeqCst) {
                if let Err(e) = d.cloud.start(app, false) {
                    ui::notify(app, &e)
                }
                if !d.test && d.profile.lock().unwrap().endpoint().is_empty() {
                    ui::open(app, "url")?;
                }
            }
            if label == "main" {
                d.broadcast(app);
            }
            #[cfg(debug_assertions)]
            if d.test {
                checks::ready(w);
            }
            Ok(yes)
        }
        "get-settings" => {
            let p = d.profile.lock().unwrap();
            let mut settings = p.settings();
            if label == "main" && p.data["importScope"] == settings["tabScope"] {
                settings["importedTabs"] = p.data["importedTabs"].clone();
            }
            Ok(settings)
        }
        "get-points" => Ok(d.profile.lock().unwrap().data["points"].clone()),
        "get-version" => Ok(json!(VERSION)),
        "bridge-state" => Ok(d.state()),
        "get-storage-integrity" => Ok(d.state()["storageIntegrity"].clone()),
        "pack-copy" if label == "pack" => {
            clipboard_win::set_clipboard_string(s(val)).map_err(|_| "Буфер обмена недоступен")?;
            Ok(yes)
        }
        "pack-proxy" if label == "pack" => Ok(proxy::check(s(val)).await),
        "pack-cache" if label == "pack" => {
            let p = d.profile.lock().unwrap();
            let scope = p.scope();
            if scope.is_empty() || scope != s(&args[1]) {
                return Err("Подключение изменилось".into());
            }
            secrets::pack_cache(&p.dir, &scope, val)
        }
        "pack-api" if label == "pack" => {
            if d.profile.lock().unwrap().scope() != s(&args[2]) {
                return Err("Подключение изменилось".into());
            }
            let mut bound = args.clone();
            bound[1]["packScope"] = args[2].clone();
            Ok(api(app, "api-call", &bound).await)
        }
        "profile-cache" if label == "main" => {
            let p = d.profile.lock().unwrap();
            let scope = p.scope();
            if scope.is_empty() || scope != s(&args[1]) {
                return Ok(V::Null);
            }
            secrets::profile_cache(&p.dir, &scope, val)
        }
        "get-work-session" if label == "main" => Ok(d.profile.lock().unwrap().session_data()),
        "save-work-session" if label == "main" => {
            d.profile.lock().unwrap().save_session(val, s(&args[1]))?;
            Ok(yes)
        }
        "set-setting" => ui::apply(app, val),
        "zoom" => {
            let z = d.profile.lock().unwrap().settings()["zoom"]
                .as_f64()
                .unwrap_or(1.);
            ui::apply(app, &json!({"zoom":z+if val=="in"{0.1}else{-0.1}}))
        }
        "toggle-aot" => {
            let top = d.profile.lock().unwrap().settings()["alwaysOnTop"] == true;
            ui::apply(app, &json!({"alwaysOnTop":!top}))
        }
        "open-pack" | "open-stats" | "open-company" | "open-settings" | "open-url" => {
            ui::open(app, &op[5..])?;
            Ok(yes)
        }
        "drag" | "aux-window-drag-start" => {
            let _ = w.start_dragging();
            Ok(yes)
        }
        "aux-window-drag-move" | "aux-window-drag-end" => Ok(yes),
        "window-control" => {
            ui::control(w, val)?;
            Ok(yes)
        }
        "close-pack-window"
        | "close-settings-window"
        | "close-stats-window"
        | "close-company-window"
            if label != "main" =>
        {
            placement::save(w);
            ui::send(app, label, "prepare-close", &V::Null);
            let close = w.clone();
            tauri::async_runtime::spawn(async move {
                tokio::time::sleep(Duration::from_millis(190)).await;
                let _ = close.destroy();
            });
            Ok(yes)
        }
        "get-mcc-3ds" | "set-mcc-3ds" if label == "settings" => secrets::handle(&d, op, val),
        "copy-mcc-3ds" if label == "main" => secrets::handle(&d, op, val),
        "choose-custom-theme-bg" if label == "settings" => secrets::background().await,
        "get-storage-info" => {
            let dir = d.profile.lock().unwrap().dir.clone();
            let app_bytes = std::env::current_exe()
                .and_then(std::fs::metadata)
                .map(|m| m.len())
                .unwrap_or_default();
            let mut bytes = size(&dir.join("profile-cache"));
            for profile in ["local-webview", "google-webview"] {
                bytes += size(&dir.join(profile).join("EBWebView/Default/Cache"));
            }
            Ok(json!({"appBytes":app_bytes,"cacheBytes":bytes,"userData":dir}))
        }
        "clear-cache" => {
            {
                let p = d.profile.lock().unwrap();
                let dir = p.dir.join("profile-cache");
                if dir.exists() {
                    std::fs::remove_dir_all(dir).map_err(|e| e.to_string())?;
                }
            }
            secrets::clear_cache(app)?;
            Ok(yes)
        }
        "open-bridge-login" | "reconnect-bridge" | "logout" | "reload-web" | "set-web-url" => {
            connect(app, op, val).await
        }
        "web-message" => {
            match s(&val["type"]) {
                "THEME_COLORS" => ui::send(app, "main", "theme-colors", &val["payload"]),
                "POINT_EVENT" | "STATUS_EVENT" => ui::score(app, &val["payload"])?,
                _ => {}
            }
            Ok(yes)
        }
        "write-barrier-result" => {
            let mut listeners = d.barriers.lock().unwrap();
            let id = s(&val["id"]);
            if listeners.get(id).is_some_and(|(source, _)| source == label) {
                if let Some((_, tx)) = listeners.remove(id) {
                    let _ = tx.send(val.clone());
                }
            }
            Ok(yes)
        }
        "write-queue-retry-blocked" | "write-queue-archive-blocked" if label == "main" => {
            let archive = op.ends_with("archive-blocked");
            if archive
                && !secrets::confirm(
                    "Сохранить заблокированные операции в архив и убрать их из очереди?",
                )
                .await
            {
                return Ok(json!({"ok":false,"canceled":true,"error":"Архивация отменена"}));
            }
            let r = d.queue.book.lock().unwrap().resolve(val, archive)?;
            d.queue.wake.notify_one();
            d.broadcast(app);
            Ok(r)
        }
        "api-call" | "legacy-call" | "api-batch" => Ok(api(app, op, args).await),
        "get-update-state" | "check-for-updates" | "download-update" | "install-update"
        | "get-rollback-info" | "rollback-update" => Ok(d.updates.action(app, op).await),
        #[cfg(debug_assertions)]
        "self-check" if d.test => {
            checks::completed(app, label, val);
            Ok(yes)
        }
        _ => Err("Неизвестный вызов приложения".into()),
    }
}
#[tauri::command]
async fn desktop(window: WebviewWindow, operation: String, args: V) -> Result<V, String> {
    if !matches!(
        window.label(),
        "main" | "settings" | "url" | "stats" | "company" | "pack"
    ) || !window.url().ok().is_some_and(|u| {
        matches!(u.scheme(), "http" | "https") && u.host_str() == Some("tauri.localhost")
    }) {
        return Err("Only local app windows can use desktop commands".into());
    }
    Ok(dispatch(&window, &operation, &args)
        .await
        .unwrap_or_else(|e| err("DESKTOP_ERROR", &e)))
}

#[cfg(debug_assertions)]
mod checks;

fn main() {
    #[cfg(debug_assertions)]
    if std::env::args().any(|a| a == "--login-probe") {
        checks::login_probe();
        return;
    }
    let test = cfg!(debug_assertions) && std::env::args().any(|a| a == "--self-check");
    let mut builder = tauri::Builder::default();
    if !test {
        builder = builder.plugin(tauri_plugin_single_instance::init(|app, argv, _| {
            if octo::dispatch(app, &argv) {
                return;
            }
            if let Some(win) = app.get_webview_window("main") {
                ui::show(&win);
            }
        }));
    }
    let result = builder
        .invoke_handler(tauri::generate_handler![desktop])
        .on_window_event(ui::on_close)
        .setup(move |app| {
            let home = if test {
                std::env::temp_dir().join(format!("sproutg-offline-{}", uuid::Uuid::new_v4()))
            } else {
                PathBuf::from(std::env::var_os("APPDATA").ok_or("APPDATA")?).join("SproutG")
            };
            let state = Desktop::new(&home, test).map_err(std::io::Error::other)?;
            app.manage(state);
            ui::open(app.handle(), "main").map_err(std::io::Error::other)?;
            tauri::async_runtime::spawn(queue::worker(app.handle().clone()));
            if !test {
                let handle = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    tokio::time::sleep(Duration::from_secs(3)).await;
                    let mut ticks = 0;
                    loop {
                        let _ = handle
                            .state::<Desktop>()
                            .updates
                            .action(&handle, "scheduled")
                            .await;
                        tokio::time::sleep(Duration::from_secs(300)).await;
                        ticks += 1;
                        if ticks % 2 == 0 {
                            let _ = ui::score(
                                &handle,
                                &json!({"delta":1,"key":"Desktop:Active10min","ts":now()}),
                            );
                        }
                    }
                });
            } else {
                #[cfg(debug_assertions)]
                checks::start(app.handle());
            }
            Ok(())
        })
        .run(tauri::generate_context!());
    if let Err(e) = result {
        eprintln!("{e}");
        if !test {
            rfd::MessageDialog::new()
                .set_title("SproutG")
                .set_description(e.to_string())
                .show();
        }
        std::process::exit(1)
    }
}

#[cfg(test)]
mod read_tests {
    use super::*;
    #[test]
    fn filter_reads_use_the_long_deadline_even_in_batches() {
        for action in [
            "o1.groupDateList",
            "o1.workLists",
            "o1.cleanupList",
            "o1.profileByRow",
        ] {
            assert_eq!(read_timeout(&json!({"action":action})), 60);
        }
        assert_eq!(
            read_timeout(&json!({"type":"API_BATCH","calls":[{"action":"o1.profileByRow"}]})),
            60
        );
        assert_eq!(read_timeout(&json!({"action":"mcc.profile"})), 90);
        assert_eq!(read_timeout(&json!({"action":"meta.config"})), 30);
    }
}
