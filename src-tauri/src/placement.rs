//! Only snapshot at close/exit. Coordinates are logical offsets from a monitor's work area.
use crate::{Desktop, V};
use ::windows::Win32::UI::WindowsAndMessaging::{
    GetWindowPlacement, SW_SHOWMAXIMIZED, WINDOWPLACEMENT, WPF_RESTORETOMAXIMIZED,
};
use serde_json::json;
use tauri::{AppHandle, Manager, PhysicalPosition, PhysicalSize, WebviewWindow};

fn snapshot(w: &WebviewWindow) -> Option<V> {
    if (w.label() == "google" && !w.is_visible().ok()?) || w.is_fullscreen().ok()? {
        return None;
    }
    let monitor = w.current_monitor().ok()??;
    let scale = monitor.scale_factor();
    let hwnd = w.hwnd().ok()?;
    let mut state = WINDOWPLACEMENT {
        length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
        ..Default::default()
    };
    // SAFETY: this is our live top-level HWND and the output buffer has the native size.
    unsafe { GetWindowPlacement(hwnd, &mut state).ok()? };
    // Windows returns the normal outer rectangle in workspace coordinates even
    // for a minimized or maximized window. The taskbar offset is already removed.
    let r = state.rcNormalPosition;
    if r.right <= r.left || r.bottom <= r.top {
        return None;
    }
    let maximized = state.showCmd == SW_SHOWMAXIMIZED.0 as u32
        || (state.flags.0 & WPF_RESTORETOMAXIMIZED.0 != 0 && w.is_minimized().ok()?);
    Some(json!({
        "screen":monitor.name(),
        "x":f64::from(r.left - monitor.position().x) / scale,
        "y":f64::from(r.top - monitor.position().y) / scale,
        "width":f64::from(r.right-r.left) / scale,
        "height":f64::from(r.bottom-r.top) / scale,
        "maximized":maximized
    }))
}

pub fn save(w: &WebviewWindow) {
    save_windows(w.app_handle(), std::iter::once(w.clone()));
}

pub fn save_all(app: &AppHandle) {
    save_windows(app, app.webview_windows().into_values());
}

fn save_windows(app: &AppHandle, windows: impl Iterator<Item = WebviewWindow>) {
    // Don't hold the settings lock across calls to the UI thread.
    let values: Vec<_> = windows
        .filter_map(|w| Some((w.label().to_owned(), snapshot(&w)?)))
        .collect();
    if values.is_empty() {
        return;
    }
    let _ = app.state::<Desktop>().profile.lock().unwrap().change(|db| {
        if !db["placements"].is_object() {
            db["placements"] = json!({});
        }
        for (label, value) in values {
            db["placements"][label] = value;
        }
    });
}

// Clamp one axis in physical pixels. Preserve fractional logical sizes across DPI changes.
fn fit(
    origin: i32,
    available: u32,
    scale: f64,
    offset: Option<f64>,
    size: f64,
    min: f64,
    frame: u32,
) -> (i32, u32) {
    let outer = ((size * scale).round() as u32)
        .max(((min * scale).round() as u32).saturating_add(frame))
        .min(available);
    let room = available - outer;
    let delta = offset
        .map(|v| ((v * scale).round() as u32).min(room))
        .unwrap_or(room / 2);
    (
        origin.saturating_add(delta as i32),
        outer.saturating_sub(frame).max(1),
    )
}

pub fn restore(w: &WebviewWindow, default: (f64, f64), min: (f64, f64)) -> tauri::Result<()> {
    let saved = {
        let d = w.state::<Desktop>();
        let p = d.profile.lock().unwrap();
        let entry = &p.data["placements"][w.label()];
        if entry.is_object() {
            entry.clone()
        } else if w.label() == "main" {
            p.data["window"]["bounds"].clone()
        } else {
            V::Null
        }
    };
    let screen = saved["screen"].as_str();
    let preferred = w
        .available_monitors()?
        .into_iter()
        .find(|m| screen.is_some() && m.name().map(String::as_str) == screen);
    let keep_position = preferred.is_some();
    let Some(monitor) = preferred
        .or_else(|| {
            w.app_handle()
                .get_webview_window("main")?
                .current_monitor()
                .ok()
                .flatten()
        })
        .or(w.primary_monitor()?)
    else {
        return Ok(());
    };
    let area = monitor.work_area();
    if area.size.width == 0 || area.size.height == 0 {
        return Ok(());
    }
    let scale = monitor.scale_factor();
    let outer = w.outer_size()?;
    let inner = w.inner_size()?;
    let ratio = scale / w.scale_factor()?;
    let frame_x = (f64::from(outer.width.saturating_sub(inner.width)) * ratio).round() as u32;
    let frame_y = (f64::from(outer.height.saturating_sub(inner.height)) * ratio).round() as u32;
    let offset = |key: &str| {
        if keep_position {
            saved[key].as_f64()
        } else {
            None
        }
    };
    let extent = |key: &str, fallback: f64, frame: u32| {
        let size = saved[key].as_f64().filter(|v| *v > 0.).unwrap_or(fallback);
        // Builds before 3.1.4 only remembered the main window's inner size.
        if screen.is_some() {
            size
        } else {
            size + f64::from(frame) / scale
        }
    };
    let (x, width) = fit(
        area.position.x,
        area.size.width,
        scale,
        offset("x"),
        extent("width", default.0, frame_x),
        min.0,
        frame_x,
    );
    let (y, height) = fit(
        area.position.y,
        area.size.height,
        scale,
        offset("y"),
        extent("height", default.1, frame_y),
        min.1,
        frame_y,
    );
    w.set_position(PhysicalPosition::new(x, y))?;
    w.set_size(PhysicalSize::new(width, height))?;
    if saved["maximized"] == true && w.label() != "url" {
        w.maximize()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scale_frame_and_left_hand_display() {
        assert_eq!(
            fit(-1920, 1920, 1.25, Some(12.8), 420., 340., 0),
            (-1904, 525)
        );
        assert_eq!(fit(0, 1440, 1.5, Some(12.8), 420., 340., 24), (19, 606));
        assert_eq!(fit(0, 1080, 1.25, Some(0.), 712.8, 560., 0), (0, 891));
    }
    #[test]
    fn unplugged_or_smaller_display() {
        assert_eq!(fit(24, 1280, 1., None, 420., 340., 0), (454, 420));
        assert_eq!(fit(0, 900, 1., Some(800.), 334., 280., 0), (566, 334));
        assert_eq!(fit(40, 650, 1., Some(-80.), 900., 280., 0), (40, 650));
        assert_eq!(fit(0, 900, 1., Some(-10.), 10., 280., 0), (0, 280));
    }
}
