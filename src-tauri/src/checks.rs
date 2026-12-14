//! Only compiled in debug builds. No network, normal profile, installer or live table.
use crate::*;
use std::sync::atomic::AtomicUsize;
static OK: AtomicUsize = AtomicUsize::new(0);
pub fn start(app: &AppHandle) {
    let a = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_secs(31)).await;
        eprintln!(
            "UI test timeout {:?} {:?}",
            a.webview_windows().keys(),
            a.state::<Desktop>().cloud.status()
        );
        a.exit(2)
    });
}
pub fn ready(w: &WebviewWindow) {
    println!("Local document {} ready", w.label());
    if let Err(e) = w.eval(include_str!("../frontend/check.js")) {
        eprintln!("{e}");
        w.app_handle().exit(1);
    }
}
pub fn completed(app: &AppHandle, label: &str, val: &V) {
    println!("Tested {label}: {val}");
    if val["ok"] != true {
        app.exit(3);
        return;
    }
    if OK.fetch_add(1, Ordering::SeqCst) == 4 {
        println!("SproutG WebView2 smoke tests OK");
        app.exit(0);
    }
}

// Open the existing deployment signed out, using a fresh, isolated WebView2
// profile. No UI, API calls, updater, worker, saved cookies or credentials.
pub fn login_probe() {
    tauri::Builder::default()
        .setup(|app| {
            let old = PathBuf::from(std::env::var_os("APPDATA").ok_or("APPDATA")?).join("SproutG");
            let p =
                store::read(&old.join("sproutg-desktop.json")).map_err(std::io::Error::other)?;
            let url =
                store::normalize_url(s(&p["web"]["url"])).ok_or("No configured deployment")?;
            let temp =
                std::env::temp_dir().join(format!("sproutg-google-probe-{}", uuid::Uuid::new_v4()));
            let mut d = Desktop::new(&temp, false).map_err(std::io::Error::other)?;
            d.profile.get_mut().unwrap().data["endpoint"] = json!(url);
            app.manage(d);
            let a = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                let d = a.state::<Desktop>();
                if d.cloud.start(&a, false).is_err() {
                    eprintln!("WebView2 launch failed");
                    a.exit(2);
                    return;
                }
                for _ in 0..60 {
                    tokio::time::sleep(Duration::from_millis(500)).await;
                    let state = d.cloud.status();
                    if state["status"] == "login-required" || state["ready"] == true {
                        if let Some(w) = a.get_webview_window("google") {
                            if let Ok(url) = w.url() {
                                let host = url.host_str().unwrap_or_default();
                                if host == "accounts.google.com" || state["ready"] == true {
                                    println!(
                                        "Deployment reached {} / {}. No sheet request made.",
                                        host, state["status"]
                                    );
                                    a.exit(0);
                                    return;
                                }
                            }
                        }
                    }
                }
                eprintln!(
                    "No sign-in navigation, state {}",
                    d.cloud.status()["status"]
                );
                a.exit(2);
            });
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("Probe failed");
}
