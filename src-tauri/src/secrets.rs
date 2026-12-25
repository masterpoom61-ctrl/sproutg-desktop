use crate::{s, AppHandle, Desktop, Res, V};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::json;
use tauri::Manager;
use webview2_com::{
    ClearBrowsingDataCompletedHandler,
    Microsoft::Web::WebView2::Win32::{
        ICoreWebView2Profile2, ICoreWebView2_13, COREWEBVIEW2_BROWSING_DATA_KINDS_DISK_CACHE,
    },
};
use windows::{
    core::{Interface, PCWSTR},
    Win32::{
        Foundation::{LocalFree, HLOCAL},
        Security::Cryptography::{
            CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
        },
    },
};

pub(crate) fn protect(value: &[u8], encrypt: bool) -> Res<Vec<u8>> {
    if value.is_empty() {
        return Ok(vec![]);
    }
    let input = CRYPT_INTEGER_BLOB {
        cbData: u32::try_from(value.len()).map_err(|e| e.to_string())?,
        pbData: value.as_ptr().cast_mut(),
    };
    let mut output = CRYPT_INTEGER_BLOB::default();
    // SAFETY: input is valid for this synchronous operation. DPAPI returns a
    // LocalAlloc buffer, which is copied then immediately released with LocalFree.
    unsafe {
        let sealed = if encrypt {
            CryptProtectData(
                &input,
                PCWSTR::null(),
                None,
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        } else {
            CryptUnprotectData(
                &input,
                None,
                None,
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        };
        sealed.map_err(|_| "Windows не смогла открыть защищённое значение".to_string())?;
        if output.pbData.is_null() {
            return Err("Пустой ответ Windows".into());
        }
        let result = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
        let _ = LocalFree(Some(HLOCAL(output.pbData.cast())));
        Ok(result)
    }
}
pub fn handle(d: &Desktop, op: &str, val: &V) -> Res<V> {
    let mut p = d.profile.lock().unwrap();
    if op == "set-mcc-3ds" {
        let text = val.as_str().ok_or("Ожидался текст")?;
        if text.len() > 64000 {
            return Err("Превышен размер текста".into());
        }
        let encrypted = STANDARD.encode(protect(text.as_bytes(), true)?);
        p.change(|v| {
            v["legacy3ds"] = json!(false);
            v["dpapi3ds"] = json!(encrypted)
        })?;
    } else {
        if p.data["legacy3ds"] == true {
            return Err("Введите текст 3DS ещё раз после перехода с Electron.".into());
        }
        let raw = STANDARD
            .decode(s(&p.data["dpapi3ds"]))
            .map_err(|_| "Ошибка сохранённых данных 3DS")?;
        let text =
            String::from_utf8(protect(&raw, false)?).map_err(|_| "Невозможно открыть 3DS")?;
        if op == "get-mcc-3ds" {
            return Ok(json!({"ok":true,"value":text}));
        }
        if text.is_empty() {
            return Err("Укажите текст 3DS в настройках".into());
        }
        clipboard_win::set_clipboard_string(&text).map_err(|_| "Буфер обмена недоступен")?;
    }
    Ok(json!({"ok":true}))
}
pub async fn confirm(message: &str) -> bool {
    rfd::AsyncMessageDialog::new()
        .set_title("SproutG")
        .set_description(message)
        .set_buttons(rfd::MessageButtons::OkCancel)
        .show()
        .await
        == rfd::MessageDialogResult::Ok
}
pub async fn background() -> Res<V> {
    let Some(file) = rfd::AsyncFileDialog::new()
        .add_filter("Фон темы", &["png", "jpg", "jpeg"])
        .pick_file()
        .await
    else {
        return Ok(json!({"ok":true,"canceled":true}));
    };
    if file.path().metadata().map_err(|e| e.to_string())?.len() > 6 * 1024 * 1024 {
        return Err("Максимальный размер файла — 6 МБ".into());
    }
    let bytes = file.read().await;
    let mime = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        "image/png"
    } else if bytes.starts_with(&[255, 216, 255]) {
        "image/jpeg"
    } else {
        return Err("Ожидался PNG или JPEG".into());
    };
    Ok(json!({"ok":true,"path":format!("data:{mime};base64,{}",STANDARD.encode(bytes))}))
}
pub fn clear_cache(app: &AppHandle) -> Res<()> {
    for label in ["main", "google"] {
        if let Some(window) = app.get_webview_window(label) {
            window
                .with_webview(|webview| {
                    // SAFETY: run on the owning UI thread. Clear only the HTTP disk
                    // cache of this WebView2 profile; keep drafts and Google cookies.
                    let request = || -> windows::core::Result<()> {
                        unsafe {
                            let view: ICoreWebView2_13 =
                                webview.controller().CoreWebView2()?.cast()?;
                            let profile: ICoreWebView2Profile2 = view.Profile()?.cast()?;
                            profile.ClearBrowsingData(
                                COREWEBVIEW2_BROWSING_DATA_KINDS_DISK_CACHE,
                                &ClearBrowsingDataCompletedHandler::create(Box::new(|result| {
                                    result
                                })),
                            )?;
                        }
                        Ok(())
                    };
                    if let Err(e) = request() {
                        eprintln!("WebView2 cache: {e}");
                    }
                })
                .map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    #[test]
    fn dpapi_round_trip() {
        let bytes = b"test-value-only";
        let encrypted = super::protect(bytes, true).unwrap();
        assert_ne!(encrypted, bytes);
        assert_eq!(super::protect(&encrypted, false).unwrap(), bytes);
    }
}

// Only the local main view can request a snapshot for the current deployment.
pub fn profile_cache(root: &std::path::Path, scope: &str, req: &V) -> Res<V> {
    use crate::store;
    use sha2::{Digest, Sha256};
    use std::fs;
    let page = s(&req["page"]);
    let name = s(&req["name"]).trim();
    if !matches!(page, "O1" | "MCC") || name.is_empty() || scope.is_empty() {
        return Ok(V::Null);
    }
    let dir = root.join("profile-cache").join(page);
    let id = json!([scope, page, name]);
    let path = dir.join(format!("{:x}.json", Sha256::digest(id.to_string())));
    match s(&req["action"]) {
        "get" => {
            if !path.is_file() {
                return Ok(V::Null);
            }
            let data = store::read(&path)?;
            let bytes = STANDARD
                .decode(s(&data["body"]))
                .map_err(|e| e.to_string())?;
            let mut plain: V =
                serde_json::from_slice(&protect(&bytes, false)?).map_err(|e| e.to_string())?;
            if plain["id"] != id {
                return Ok(V::Null);
            }
            Ok(plain["profile"].take())
        }
        "put" => {
            let profile = &req["profile"];
            if s(&profile["profileName"]).trim() != name
                || !profile[if page == "O1" { "groups" } else { "rows" }].is_array()
            {
                return Ok(V::Null);
            }
            let plain = serde_json::to_vec(&json!({"id":id,"profile":profile}))
                .map_err(|e| e.to_string())?;
            if plain.len() > 4 * 1024 * 1024 {
                return Ok(V::Null);
            }
            let body = STANDARD.encode(protect(&plain, true)?);
            fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            let new_file = !path.exists();
            store::atomic(&path, &json!({"body":body}))?;
            if new_file {
                let mut entries: Vec<_> = fs::read_dir(dir)
                    .map_err(|e| e.to_string())?
                    .flatten()
                    .filter(|f| f.path().extension().is_some_and(|x| x == "json"))
                    .filter_map(|f| Some((f.metadata().ok()?.modified().ok()?, f.path())))
                    .collect();
                entries.sort_unstable_by_key(|e| std::cmp::Reverse(e.0));
                for (_, file) in entries.into_iter().skip(if page == "O1" { 60 } else { 30 }) {
                    let _ = fs::remove_file(file);
                }
            }
            Ok(json!(true))
        }
        "forget" => {
            if path.exists() {
                fs::remove_file(path).map_err(|e| e.to_string())?;
            }
            Ok(V::Null)
        }
        _ => Ok(V::Null),
    }
}

#[test]
fn scoped_profile_snapshot() {
    let temp = tempfile::tempdir().unwrap();
    let mut req = json!({"name":"Alpha BG","page":"O1","action":"put","profile":{"profileName":"Alpha BG","groups":[{"value":"secret-marker"}]}});
    let run = |scope: &str, r: &V| profile_cache(temp.path(), scope, r).unwrap();
    assert_eq!(run("sheet-a", &req), true);
    let file = std::fs::read_dir(temp.path().join("profile-cache/O1"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    assert!(!std::fs::read_to_string(file)
        .unwrap()
        .contains("secret-marker"));
    req["action"] = json!("get");
    assert!(run("sheet-b", &req).is_null());
    assert_eq!(run("sheet-a", &req), req["profile"]);
    req["action"] = json!("forget");
    run("sheet-a", &req);
    req["action"] = json!("get");
    assert!(run("sheet-a", &req).is_null());
}
#[test]
fn encrypted_pack_is_scoped_and_restores_order() {
    let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    std::fs::create_dir(&dir).unwrap();
    let pack =
        json!({"id":"example","step":3,"rows":[{"name":"b","F":"private-marker"},{"name":"a"}]});
    pack_cache(&dir, "first", &json!({"action":"put","pack":pack})).unwrap();
    assert!(!std::fs::read_to_string(dir.join("pack-first.json"))
        .unwrap()
        .contains("private-marker"));
    assert_eq!(
        pack_cache(&dir, "other", &json!({"action":"get"})).unwrap(),
        V::Null
    );
    assert_eq!(
        pack_cache(&dir, "first", &json!({"action":"get"})).unwrap(),
        pack
    );
    std::fs::remove_dir_all(dir).unwrap();
}
pub fn seal(value: &V) -> Res<V> {
    Ok(json!(STANDARD.encode(protect(
        &serde_json::to_vec(value).map_err(|e| e.to_string())?,
        true
    )?)))
}
pub fn unseal(value: &V) -> Res<V> {
    let bytes = STANDARD
        .decode(s(value))
        .map_err(|_| "Ошибка чтения защищённых данных")?;
    serde_json::from_slice(&protect(&bytes, false)?)
        .map_err(|_| "Повреждены защищённые данные".into())
}
pub fn pack_cache(dir: &std::path::Path, scope: &str, request: &V) -> Res<V> {
    let file = dir.join(format!("pack-{scope}.json"));
    match s(&request["action"]) {
        "get" if !file.exists() => Ok(V::Null),
        "get" => unseal(&crate::store::read(&file)?["body"]),
        "put" if request["pack"]["id"].is_string() => {
            let body = seal(&request["pack"])?;
            crate::store::atomic(&file, &json!({"body":body}))?;
            Ok(json!(true))
        }
        _ => Err("Неверный формат заготовки".into()),
    }
}
