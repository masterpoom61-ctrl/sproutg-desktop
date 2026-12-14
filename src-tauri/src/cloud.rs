use crate::{err, now, s, Desktop, Res, V};
use serde_json::json;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};
use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindowBuilder};
use tokio::sync::{oneshot, Notify, Semaphore};
use url::Url;
use webview2_com::{take_pwstr, WebMessageReceivedEventHandler};
use windows::core::PWSTR;

#[derive(Default)]
struct Link {
    id: String,
    path: String,
    phase: u64,
    status: String,
    version: String,
    message: String,
    pending: HashMap<String, oneshot::Sender<V>>,
    total: u64,
    ok: u64,
    elapsed: u64,
    last: u64,
    last_action: String,
    finished: u64,
}
impl Link {
    fn transition(&mut self, id: &str, status: &str, message: &str) -> Option<u64> {
        if self.id != id || self.status == status {
            return None;
        }
        self.phase += 1;
        self.status = status.into();
        self.message = message.into();
        self.pending.clear();
        Some(self.phase)
    }

    fn expire(&mut self, id: &str, phase: u64) -> bool {
        self.phase == phase && self.status == "connecting" && self.transition(
            id, "timeout", "Apps Script не ответил за 30 секунд. Проверьте сеть и нажмите «Переподключить».",
        ).is_some()
    }
}
pub struct Cloud {
    inner: Mutex<Link>,
    requests: Arc<Semaphore>,
    reads: Arc<Semaphore>,
    background: Arc<Semaphore>,
    connected: Notify,
}
impl Default for Cloud {
    fn default() -> Self {
        Self {
            inner: Mutex::new(Link::default()),
            requests: Arc::new(Semaphore::new(6)),
            reads: Arc::new(Semaphore::new(5)),
            background: Arc::new(Semaphore::new(2)),
            connected: Notify::new(),
        }
    }
}
fn allowed(u: &Url) -> bool {
    u.scheme() == "https"
        && u.port().is_none()
        && u.username().is_empty()
        && u.password().is_none()
        && matches!(
            u.host_str(),
            Some(
                "script.google.com"
                    | "accounts.google.com"
                    | "accounts.youtube.com"
                    | "myaccount.google.com"
                    | "www.google.com"
                    | "consent.google.com"
            )
        )
}
fn right_source(url: &Url, path: &str, test: bool) -> bool {
    if test {
        return url.host_str() == Some("tauri.localhost") && url.path() == "/testing/google.html";
    }
    if !allowed(url) || url.host_str() != Some("script.google.com") {
        return false;
    }
    let p = url.path().trim_end_matches('/');
    if p == path {
        return true;
    }
    let Some(rest) = p.strip_prefix("/macros/u/") else {
        return false;
    };
    let Some((account, link)) = rest.split_once('/') else {
        return false;
    };
    !account.is_empty()
        && account.bytes().all(|c| c.is_ascii_digit())
        && format!("/macros/{link}") == path
}
impl Cloud {
    pub fn compatible(&self) -> bool {
        let l = self.inner.lock().unwrap();
        l.status == "ready"
            && semver::Version::parse(&l.version).is_ok_and(|v| v >= semver::Version::new(2, 4, 1))
    }
    pub fn status(&self) -> V {
        let l = self.inner.lock().unwrap();
        json!({"status":l.status,"ready":l.status=="ready","bridgeVersion":l.version,"version":l.version,
            "message":l.message,"error":if matches!(l.status.as_str(),"timeout"|"error"|"disconnected"){&l.message}else{""},
            "metrics":{"total":l.total,"success":l.ok,"failed":l.total-l.ok,"lastDurationMs":l.last,"lastFinishedAt":l.finished,
                "avgDurationMs":l.elapsed/l.total.max(1),"lastAction":l.last_action,"pending":l.pending.len(),"queued":0}})
    }
    fn transition(&self, app: &AppHandle, id: &str, status: &str, message: &str) {
        let Some(phase) = self.inner.lock().unwrap().transition(id, status, message) else {
            return;
        };
        // Record navigations in WebView2 order. The sign-in page may remain open
        // indefinitely. Returning to the deployment starts a fresh deadline.
        let a = app.clone();
        let id = id.to_owned();
        let connecting = status == "connecting";
        tauri::async_runtime::spawn(async move {
            let d = a.state::<Desktop>();
            d.broadcast(&a);
            if connecting {
                tokio::time::sleep(Duration::from_secs(30)).await;
                let expired = d.cloud.inner.lock().unwrap().expire(&id, phase);
                if expired {
                    d.broadcast(&a);
                }
            }
        });
    }
    fn receive(&self, app: &AppHandle, url: &str, raw: &str) {
        let Ok(url) = Url::parse(url) else { return };
        let Ok(msg) = serde_json::from_str::<V>(raw) else {
            return;
        };
        let payload = &msg["data"];
        {
            let mut l = self.inner.lock().unwrap();
            if !right_source(&url, &l.path, app.state::<Desktop>().test)
                || l.id.is_empty()
                || msg["sproutg"] != l.id
                || payload["bridgeNonce"] != l.id
                || payload["source"] != "sproutg-bridge"
            {
                return;
            }
            if payload["type"] == "API_RESULT" && l.status == "ready" {
                if let Some(tx) = l.pending.remove(s(&payload["id"])) {
                    let _ = tx.send(payload["result"].clone());
                }
                return;
            }
            if payload["type"] != "BRIDGE_READY" || payload["challengeId"] != l.id {
                return;
            }
            l.version = s(&payload["bridgeVersion"]).into();
            l.status = "ready".into();
            l.message.clear();
        }
        self.connected.notify_waiters();
        let d = app.state::<Desktop>();
        d.queue.wake.notify_one();
        d.broadcast(app);
        if let Some(w) = app.get_webview_window("google") {
            let _ = w.eval("window.__sgAck?.()");
            crate::placement::save(&w);
            let _ = w.hide();
            let _ = w.set_skip_taskbar(true);
        }
    }

    pub fn reset(&self) {
        *self.inner.lock().unwrap() = Link::default();
    }
    pub fn start(&self, app: &AppHandle, visible: bool) -> Res<()> {
        let d = app.state::<Desktop>();
        if app.get_webview_window("google").is_some() {
            return Err("Окно Google уже запущено.".into());
        }
        let (endpoint, dir) = {
            let p = d.profile.lock().unwrap();
            (p.endpoint(), p.dir.join("google-webview"))
        };
        let id = uuid::Uuid::new_v4().to_string();
        let test = d.test;
        let endpoint = match Url::parse(&endpoint) {
            Ok(u) if crate::store::normalize_url(u.as_str()).is_some() => u,
            _ => {
                self.reset();
                self.transition(app, "", "missing-url", "Укажите адрес SproutG.Web.");
                if visible {
                    crate::windows::open(app, "url")?;
                }
                return Ok(());
            }
        };
        let path = endpoint.path().to_string();
        *self.inner.lock().unwrap() = Link {
            id: id.clone(),
            path: path.clone(),
            ..Link::default()
        };
        self.transition(app, &id, "connecting", "");
        let script = include_str!("../frontend/google.js")
            .replace("__GENERATION__", &json!(id).to_string())
            .replace("__DEPLOYMENT__", &json!(path).to_string())
            .replace("__SELFTEST__", if test { "true" } else { "false" });
        let target = if test {
            WebviewUrl::App("testing/google.html".into())
        } else {
            WebviewUrl::External(endpoint)
        };
        let nav = app.clone();
        let nav_id = id.clone();
        let win = WebviewWindowBuilder::new(app, "google", target)
            .title("Вход в Google · SproutG")
            .inner_size(640., 790.)
            .visible(false)
            .focused(false)
            .skip_taskbar(true)
            .data_directory(dir)
            .center()
            .initialization_script_for_all_frames(script)
            .on_new_window(|_, _| tauri::webview::NewWindowResponse::Deny)
            .on_navigation(move |url| {
                if test {
                    return url.host_str() == Some("tauri.localhost");
                }
                if !allowed(url) {
                    return false;
                }
                let d = nav.state::<Desktop>();
                if right_source(url, &path, false) {
                    d.cloud.transition(&nav, &nav_id, "connecting", "");
                } else if url.host_str() != Some("script.google.com") {
                    d.cloud.transition(
                        &nav,
                        &nav_id,
                        "login-required",
                        "Войдите в Google через меню статуса.",
                    );
                }
                true
            })
            .build()
            .map_err(|e| {
                self.transition(
                    app,
                    &id,
                    "error",
                    "Не удалось открыть окно подключения Google.",
                );
                e.to_string()
            })?;
        // The remote WebView has no Tauri permissions. The only inbound data
        // accepted by native code is a response to this deployment's challenge.
        let a = app.clone();
        let attach_id = id.clone();
        win.with_webview(move |webview| {
            // SAFETY: WebView2 owns the COM callback and its arguments. Strings
            // allocated by WebView2 are taken exactly once on the UI thread.
            let attach = || -> windows::core::Result<()> {
                unsafe {
                    let view = webview.controller().CoreWebView2()?;
                    let mut token = 0;
                    let a = a.clone();
                    view.add_WebMessageReceived(
                        &WebMessageReceivedEventHandler::create(Box::new(move |_, args| {
                            let Some(args) = args else { return Ok(()) };
                            let mut url = PWSTR::null();
                            args.Source(&mut url)?;
                            let source = take_pwstr(url);
                            let mut content = PWSTR::null();
                            args.TryGetWebMessageAsString(&mut content)?;
                            let raw = take_pwstr(content);
                            if raw.starts_with('{') && raw.len() <= 16 * 1024 * 1024 {
                                let a = a.clone();
                                tauri::async_runtime::spawn(async move {
                                    a.state::<Desktop>().cloud.receive(&a, &source, &raw)
                                });
                            }
                            Ok(())
                        })),
                        &mut token,
                    )?;
                }
                Ok(())
            };
            if let Err(e) = attach() {
                eprintln!("WebView2 connection: {e}");
                a.state::<Desktop>().cloud.transition(
                    &a,
                    &attach_id,
                    "error",
                    "Не удалось подключить обработчик ответов Google.",
                );
            }
        })
        .map_err(|e| {
            self.transition(app, &id, "error", "Не удалось подключиться к WebView2.");
            e.to_string()
        })?;
        if visible && self.status()["ready"] != true {
            crate::windows::show_login(&win);
        }
        d.broadcast(app);
        Ok(())
    }
    pub async fn call(&self, app: &AppHandle, mut data: V, timeout: u64, write: bool) -> V {
        let name = if data["type"] == "API_BATCH" {
            "apiBatch"
        } else {
            s(&data["action"])
        }
        .to_owned();
        let actions = if data["type"] == "API_BATCH" {
            data["calls"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|x| x["action"].clone())
                .collect::<Vec<_>>()
        } else {
            vec![data["action"].clone()]
        };
        let policy = core_call(
            "bridge",
            json!({"actions":actions,"readOnly":!write,"fullProfile":name=="mcc.profile"}),
        );
        let generation = self.inner.lock().unwrap().id.clone();
        let connect = self.connected.notified();
        if self.status()["status"] == "connecting" {
            let _ = tokio::time::timeout(Duration::from_secs(15), connect).await;
        }
        let _background = if policy["priority"] == 3 {
            self.background.acquire().await.ok()
        } else {
            None
        };
        let _read = if !write {
            self.reads.acquire().await.ok()
        } else {
            None
        };
        let _slot = self.requests.acquire().await;
        let id = uuid::Uuid::new_v4().to_string();
        let (tx, rx) = oneshot::channel();
        {
            let mut l = self.inner.lock().unwrap();
            if l.status != "ready" || l.id != generation {
                return err(
                    "BRIDGE_NOT_READY",
                    "Откройте статус подключения и войдите в Google.",
                );
            }
            data["id"] = json!(id);
            data["source"] = json!("sproutg-desktop");
            data["bridgeNonce"] = json!(l.id);
            data["meta"] = json!({"requestId":id,"attempt":1,"client":"SproutG","version":env!("CARGO_PKG_VERSION")});
            l.pending.insert(id.clone(), tx);
        }
        let start = now();
        let script = format!("window.__sgSend?.({data})");
        let reply = if app
            .get_webview_window("google")
            .is_some_and(|win| win.eval(&script).is_ok())
        {
            match tokio::time::timeout(Duration::from_secs(timeout), rx).await {
                Ok(Ok(reply)) if reply["ok"].is_boolean() => reply,
                Ok(_) => err("BRIDGE_RESET", "Соединение было прервано"),
                Err(_) => err("BRIDGE_TIMEOUT", "Google не ответил вовремя"),
            }
        } else {
            err("BRIDGE_ERROR", "Окно Google недоступно")
        };
        {
            let mut l = self.inner.lock().unwrap();
            if l.id != generation {
                return err("BRIDGE_RESET", "Подключение изменилось");
            }
            l.pending.remove(&id);
            l.total += 1;
            l.last_action = name;
            l.finished = now();
            l.last = l.finished.saturating_sub(start);
            l.elapsed += l.last;
            if reply["ok"] == true {
                l.ok += 1
            }
        }
        app.state::<Desktop>().broadcast(app);
        reply
    }
}
use crate::core_call;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn login_does_not_consume_the_connection_timeout() {
        let mut link = Link {
            id: "current".into(),
            ..Default::default()
        };
        let first = link.transition("current", "connecting", "").unwrap();
        link.transition("current", "login-required", "");
        assert!(!link.expire("current", first));
        let after_login = link.transition("current", "connecting", "").unwrap();
        assert!(!link.expire("current", first));
        assert!(!link.expire("stale", after_login));
        assert!(link.expire("current", after_login));
        assert_eq!(link.status, "timeout");
        let retry = link.transition("current", "connecting", "").unwrap();
        link.status = "ready".into();
        assert!(!link.expire("current", retry));
    }
}
