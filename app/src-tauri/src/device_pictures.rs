//! Product pictures for device pages (OpenMouse Bridge's lookup, MIT notice in
//! `THIRD-PARTY-NOTICES.md`): Logitech renders from OpenLogi's asset mirror, cached and checked
//! by SHA-256; everything else gets a generic icon drawn by the interface.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use perihub_core::device_images::{Cache, DeviceModel, Fetch, Resolved, base_url, cache_dir, downloads_enabled};

#[derive(Default)]
struct CacheStore {
    entries: HashMap<String, Option<String>>,
}

static STORE: OnceLock<Mutex<CacheStore>> = OnceLock::new();

fn store() -> std::sync::MutexGuard<'static, CacheStore> {
    STORE.get_or_init(Default::default).lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

struct ReqwestFetch;

impl Fetch for ReqwestFetch {
    fn get(&self, url: &str, max_bytes: usize) -> perihub_core::Result<Vec<u8>> {
        if rustls::crypto::CryptoProvider::get_default().is_none() {
            #[allow(deprecated)]
            let _ = rustls::crypto::ring::default_provider().install_default();
        }
        tauri::async_runtime::block_on(async {
            let client = reqwest::Client::builder()
                .user_agent(concat!("PeriHub/", env!("CARGO_PKG_VERSION")))
                .connect_timeout(std::time::Duration::from_secs(5))
                .timeout(std::time::Duration::from_secs(10))
                .build()
                .map_err(|e| perihub_core::Error::Protocol(format!("device image client: {e}")))?;
            let response = client
                .get(url)
                .send()
                .await
                .map_err(|e| perihub_core::Error::Protocol(format!("device image request: {e}")))?;
            if !response.status().is_success() {
                return Err(perihub_core::Error::Protocol(format!(
                    "device image request failed: {}",
                    response.status()
                )));
            }
            if response.content_length().is_some_and(|length| length as usize > max_bytes) {
                return Err(perihub_core::Error::Protocol("device image is too large".into()));
            }
            let bytes =
                response.bytes().await.map_err(|e| perihub_core::Error::Protocol(format!("device image body: {e}")))?;
            if bytes.len() > max_bytes {
                return Err(perihub_core::Error::Protocol("device image is too large".into()));
            }
            Ok(bytes.to_vec())
        })
    }
}

fn base64(data: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let (a, b, c) = (chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0));
        out.push(TABLE[(a >> 2) as usize] as char);
        out.push(TABLE[(((a & 0x03) << 4) | (b >> 4)) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[(((b & 0x0f) << 2) | (c >> 6)) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(c & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

fn resolve_picture(key: String, model: DeviceModel) -> Option<String> {
    if let Some(cached) = store().entries.get(&key) {
        return cached.clone();
    }
    let result = if model.logitech {
        let cache = Cache::new(cache_dir(), base_url(), downloads_enabled());
        match cache.resolve(&model, &ReqwestFetch) {
            Ok(Resolved::Render(path)) => {
                std::fs::read(&path).ok().map(|bytes| format!("data:image/png;base64,{}", base64(&bytes)))
            }
            Ok(Resolved::NoRender(_)) => cache
                .remembered(&key)
                .and_then(|path| std::fs::read(path).ok())
                .map(|bytes| format!("data:image/png;base64,{}", base64(&bytes))),
            Err(error) => {
                log::debug!("device picture for {key}: {error}");
                cache
                    .remembered(&key)
                    .and_then(|path| std::fs::read(path).ok())
                    .map(|bytes| format!("data:image/png;base64,{}", base64(&bytes)))
            }
        }
    } else {
        None
    };
    store().entries.insert(key, result.clone());
    result
}

/// A data URL of a device's product picture, or `None` for the UI's generic icon.
#[tauri::command]
pub async fn device_picture(
    brand: Option<String>,
    name: String,
    vendor_id: Option<u16>,
    product_id: Option<u16>,
) -> Result<Option<String>, String> {
    let brand = brand.unwrap_or_default();
    let mut model = DeviceModel::from_name(&brand, &name);
    if let (Some(vendor), Some(product)) = (vendor_id, product_id) {
        model = model.with_product(vendor, product);
    }
    if !model.logitech {
        return Ok(None);
    }
    let key = format!("{brand}\u{1f}{name}\u{1f}{vendor_id:?}\u{1f}{product_id:?}");
    if let Some(cached) = store().entries.get(&key).cloned() {
        return Ok(cached);
    }
    tauri::async_runtime::spawn_blocking(move || resolve_picture(key, model)).await.map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_encodes_as_rfc4648() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
    }
}
