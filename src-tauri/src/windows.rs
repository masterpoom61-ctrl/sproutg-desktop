use crate::{now, s, Desktop, Res, V};
use serde_json::json;
use std::{sync::atomic::Ordering, time::Duration};
use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder};

pub fn send(app: &AppHandle, label: &str, event: &str, value: &V) {
    if let Some(win) = app.get_webview_window(label) {
        let _ = win.eval(format!(
            "window.__sproutgReceive?.({},{})",
            json!(event),
            value
        ));
    }
}
pub fn all(app: &AppHandle, event: &str, value: &V) {
    for label in ["main", "settings", "stats", "company"] {
        send(app, label, event, value)
    }
}
pub fn notify(app: &AppHandle, message: &str) {
    send(
        app,
        "main",
        "notice",
        &json!({"type":"error","title":"SproutG","body":message}),
    );
}
pub fn show(win: &WebviewWindow) {
    let _ = win.unminimize();
    let _ = win.show();
    let _ = win.set_focus();
}
pub fn open(app: &AppHandle, label: &str) -> Res<()> {
    let d = app.state::<Desktop>();
    if let Some(w) = app.get_webview_window(label) {
        if !d.test {
            show(&w)
        }
        return Ok(());
    }
    let (url, title, width, height, min_width, min_height) = match label {
        "main" => ("src/renderer/app.html", "SproutG", 1200., 820., 420., 560.),
        "settings" => (
            "src/settings/index.html",
            "Настройки SproutG",
            375.,
            705.,
            340.,
            500.,
        ),
        "stats" => (
            "src/stats/index.html",
            "Статистика SproutG",
            1060.,
            785.,
            540.,
            430.,
        ),
        "company" => (
            "src/company/index.html",
            "Компании SproutG",
            535.,
            720.,
            410.,
            490.,
        ),
        "url" => (
            "src/settings/url.html",
            "Подключение SproutG",
            500.,
            310.,
            380.,
            245.,
        ),
        _ => return Err("Нет такого окна".into()),
    };
    let (dir, settings, bounds) = {
        let p = d.profile.lock().unwrap();
        (
            p.dir.join("local-webview"),
            p.settings(),
            p.data["window"]["bounds"].clone(),
        )
    };
    let (w, h) = if label == "main" {
        (
            bounds["width"]
                .as_f64()
                .unwrap_or(width)
                .clamp(min_width, 2400.),
            bounds["height"]
                .as_f64()
                .unwrap_or(height)
                .clamp(min_height, 1500.),
        )
    } else {
        (width, height)
    };
    let builder = WebviewWindowBuilder::new(app, label, WebviewUrl::App(url.into()))
        .title(title)
        .decorations(false)
        // Auxiliary cards draw their own translucent surface, corners and shadow.
        .transparent(label != "main")
        .shadow(label == "main")
        .visible(false)
        .focused(false)
        .disable_drag_drop_handler()
        .resizable(label != "url")
        .inner_size(w, h)
        .min_inner_size(min_width, min_height)
        .center()
        .data_directory(dir)
        .enable_clipboard_access()
        .always_on_top(settings["alwaysOnTop"] == true)
        .on_navigation(|u| {
            matches!(u.scheme(), "http" | "https") && u.host_str() == Some("tauri.localhost")
        })
        .on_new_window(|_, _| tauri::webview::NewWindowResponse::Deny);
    let window = builder.build().map_err(|e| e.to_string())?;
    if label == "main" {
        let _ = window.set_zoom(settings["zoom"].as_f64().unwrap_or(1.));
    }
    if !d.test {
        let copy = window.clone();
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(Duration::from_secs(3)).await;
            if !copy.is_visible().unwrap_or(true) {
                let _ = copy.show();
            }
        });
    }
    Ok(())
}
pub fn remember(app: &AppHandle) {
    let Some(w) = app.get_webview_window("main") else {
        return;
    };
    if w.is_minimized().unwrap_or(true) || w.is_maximized().unwrap_or(true) {
        return;
    }
    if let (Ok(size), Ok(scale)) = (w.inner_size(), w.scale_factor()) {
        let logical = size.to_logical::<f64>(scale);
        let _ = app.state::<Desktop>().profile.lock().unwrap().change(|v| {
            v["window"]["bounds"] = json!({"width":logical.width,"height":logical.height});
        });
    }
}
pub fn apply(app: &AppHandle, partial: &V) -> Res<V> {
    let settings = app
        .state::<Desktop>()
        .profile
        .lock()
        .unwrap()
        .merge(partial)?;
    for label in ["main", "stats", "settings", "company"] {
        if let Some(w) = app.get_webview_window(label) {
            let _ = w.set_always_on_top(settings["alwaysOnTop"] == true);
            if label == "main" {
                let _ = w.set_zoom(settings["zoom"].as_f64().unwrap_or(1.));
            }
        }
    }
    all(app, "apply-settings", &settings);
    Ok(settings)
}
pub fn score(app: &AppHandle, payload: &V) -> Res<()> {
    let delta = app
        .state::<Desktop>()
        .profile
        .lock()
        .unwrap()
        .score(payload)?;
    if let Some((points, summary)) = delta {
        all(app, "points-updated", &points);
        send(app, "main", "points-delta", &summary)
    }
    Ok(())
}
pub async fn barrier(app: &AppHandle, reason: &str) -> Res<()> {
    let d = app.state::<Desktop>();
    if d.closing.swap(true, Ordering::AcqRel) {
        return Err("Уже выполняется сохранение".into());
    }
    let result = prepare(app, reason).await;
    if result.is_err() {
        release(app);
    }
    result
}
async fn prepare(app: &AppHandle, reason: &str) -> Res<()> {
    let d = app.state::<Desktop>();
    for label in ["main", "company"] {
        let Some(w) = app.get_webview_window(label) else {
            continue;
        };
        let id = uuid::Uuid::new_v4().to_string();
        let (tx, rx) = tokio::sync::oneshot::channel();
        d.barriers
            .lock()
            .unwrap()
            .insert(id.clone(), (label.into(), tx));
        let request = json!({"id":id,"reason":reason,"allowDurableFailures":reason=="quit"});
        w.eval(format!(
            "window.__sproutgReceive?.('prepare-write-barrier',{request})"
        ))
        .map_err(|e| e.to_string())?;
        let answer = tokio::time::timeout(Duration::from_secs(30), rx).await;
        d.barriers.lock().unwrap().remove(&id);
        match answer {
            Ok(Ok(reply)) if reply["ok"] == true => {}
            Ok(Ok(reply)) => {
                return Err(reply["error"]
                    .as_str()
                    .unwrap_or("Остались несохранённые изменения")
                    .into())
            }
            _ => {
                return Err(
                    "Нет подтверждения от редактора. Проверьте незавершённые правки.".into(),
                )
            }
        }
    }
    d.frozen.store(true, Ordering::Release);
    let until = now()
        + if reason == "install-update" {
            60000
        } else {
            800
        };
    loop {
        let (pending, issue) = {
            let b = d.queue.book.lock().unwrap();
            (b.pending(), b.fault.clone())
        };
        if !issue.is_empty() {
            return Err(issue);
        }
        if pending == 0 || reason == "quit" {
            return Ok(());
        }
        if now() > until {
            return Err(format!(
                "В очереди {pending} записей. Дождитесь подтверждения Google."
            ));
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}
pub fn release(app: &AppHandle) {
    let d = app.state::<Desktop>();
    d.barriers.lock().unwrap().clear();
    d.frozen.store(false, Ordering::Release);
    d.closing.store(false, Ordering::Release);
    all(app, "release-write-barrier", &V::Null)
}
pub async fn quit(app: AppHandle) {
    match barrier(&app, "quit").await {
        Ok(()) => {
            remember(&app);
            app.exit(0);
        }
        Err(e) => notify(&app, &e),
    }
}
pub fn on_close(w: &tauri::Window, event: &tauri::WindowEvent) {
    let tauri::WindowEvent::CloseRequested { api, .. } = event else {
        return;
    };
    let app = w.app_handle().clone();
    match w.label() {
        "main" => {
            api.prevent_close();
            tauri::async_runtime::spawn(quit(app));
        }
        "google" => {
            api.prevent_close();
            let _ = w.hide();
            let _ = w.set_skip_taskbar(true);
        }
        "company" => {
            api.prevent_close();
            send(&app, "company", "native-close-request", &V::Null);
        }
        _ => {}
    }
}
pub fn control(w: &WebviewWindow, action: &V) -> Res<()> {
    let app = w.app_handle().clone();
    match s(action) {
        "minimize" => w.minimize(),
        "maximize-toggle" => {
            if w.is_maximized().unwrap_or(false) {
                w.unmaximize()
            } else {
                w.maximize()
            }
        }
        "fullscreen" => w.set_fullscreen(!w.is_fullscreen().unwrap_or(false)),
        "close" => {
            tauri::async_runtime::spawn(quit(app));
            Ok(())
        }
        _ => return Err("Неизвестная команда окна".into()),
    }
    .map_err(|e| e.to_string())
}
