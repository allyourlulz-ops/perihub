//! On-screen alert banner above borderless apps, as OpenMouse Bridge shows for low battery
//! and game profiles: a borderless, always-on-top, unfocused Tauri window at the top of the
//! screen, hidden again after a few seconds.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use tauri::{AppHandle, Manager as _, WebviewUrl, WebviewWindowBuilder};

const OVERLAY: &str = "alert-overlay";
const HOLD: Duration = Duration::from_millis(3200);

static GENERATION: AtomicU64 = AtomicU64::new(0);

fn js_string(value: &str) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| "\"\"".into())
}

/// Shows a banner over every other window. Failures are logged and never interrupt the caller.
pub fn show(app: &AppHandle, title: &str, detail: &str) {
    let generation = GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
    let script = format!(
        "window.__perihubAlert = {{ title: {}, detail: {} }};",
        js_string(title),
        js_string(detail)
    );
    let window = match app.get_webview_window(OVERLAY) {
        Some(window) => {
            let _ = window.eval(format!(
                "window.__showAlert && window.__showAlert({}, {})",
                js_string(title),
                js_string(detail)
            ));
            window
        }
        None => {
            let built = WebviewWindowBuilder::new(app, OVERLAY, WebviewUrl::App("overlay.html".into()))
                .title("PeriHub alert")
                .inner_size(440.0, 92.0)
                .decorations(false)
                .always_on_top(true)
                .skip_taskbar(true)
                .focused(false)
                .resizable(false)
                .visible(false)
                .center()
                .initialization_script(script)
                .build();
            match built {
                Ok(window) => window,
                Err(error) => {
                    log::warn!("cannot create the alert overlay: {error}");
                    return;
                }
            }
        }
    };
    let _ = window.show();
    let thread_window = window.clone();
    std::thread::spawn(move || {
        std::thread::sleep(HOLD);
        if GENERATION.load(Ordering::SeqCst) == generation {
            let _ = thread_window.hide();
        }
    });
}
