//! Fork addition: the Receivers page lists the paired slots of Unifying, Nano and Logi Bolt receivers.
//! It only reads the receivers' HID++ registers; nothing on this page pairs or unpairs a device.

use perihub_core::hidpp::pairing::{self, ReceiverPairing};
use serde::Serialize;

#[derive(Serialize)]
pub struct ReceiversPairing {
    receivers: Vec<ReceiverPairing>,
    /// Receivers found that could not be opened, with the reason.
    refused: Vec<String>,
}

/// Every receiver that pairs, with what is paired with it. Reads only.
#[tauri::command]
pub async fn receivers_pairing() -> Result<ReceiversPairing, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let (opened, refused) = pairing::open_receivers(None).map_err(|e| e.to_string())?;
        let receivers =
            opened.iter().filter_map(|r| pairing::read_receiver(&mut r.io(), r.product_id)).collect();
        Ok(ReceiversPairing { receivers, refused })
    })
    .await
    .map_err(|e| e.to_string())?
}
