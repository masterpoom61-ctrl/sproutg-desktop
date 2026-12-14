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

fn protect(value: &[u8], encrypt: bool) -> Res<Vec<u8>> {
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
