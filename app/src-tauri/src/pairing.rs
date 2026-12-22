//! Fork addition: the Receivers page (pairing and unpairing on Unifying, Nano and Logi Bolt receivers), the part of
//! Logitech's Unifying Software this fork reimplements. The protocol is in `perihub_core::hidpp::pairing`.
//!
//! Listing only reads. Pairing and unpairing are sent only when the user asks, never in read-only mode, and one
//! session at a time; its steps come to the page as `pairing` events.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};

use perihub_core::hidpp::pairing::{self, Command, Discovered, PairingEvent, ReceiverPairing};
use serde::Serialize;
use tauri::{AppHandle, Emitter};

/// The running session: what the page sends into it.
struct Running {
    product_id: u16,
    commands: mpsc::Sender<Command>,
    cancel: Arc<AtomicBool>,
}

static RUNNING: Mutex<Option<Running>> = Mutex::new(None);

#[derive(Serialize)]
pub struct ReceiversPairing {
    receivers: Vec<ReceiverPairing>,
    /// Receivers found that could not be opened, with the reason.
    refused: Vec<String>,
    /// A session is running on this receiver.
    session: Option<u16>,
}

#[derive(Clone, Serialize)]
struct Progress {
    product_id: u16,
    event: PairingEvent,
}

fn running() -> std::sync::MutexGuard<'static, Option<Running>> {
    RUNNING.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Every receiver that pairs, with what is paired with it.
#[tauri::command]
pub async fn receivers_pairing() -> Result<ReceiversPairing, String> {
    let session = running().as_ref().map(|r| r.product_id);
    tauri::async_runtime::spawn_blocking(move || {
        let (opened, refused) = pairing::open_receivers(None).map_err(|e| e.to_string())?;
        let receivers = opened
            .iter()
            .filter(|r| Some(r.product_id) != session)
            .filter_map(|r| pairing::read_receiver(&mut r.io(), r.product_id))
            .collect();
        Ok(ReceiversPairing { receivers, refused, session })
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Opens the pairing lock (Unifying, Nano) or discovery (Bolt) on the receiver with `product_id`.
#[tauri::command]
pub fn receiver_pair_start(app: AppHandle, product_id: u16) -> Result<(), String> {
    perihub_core::writes::refuse_if_read_only().map_err(|e| e.to_string())?;
    let mut slot = running();
    if slot.is_some() {
        return Err("a pairing is already running".into());
    }
    let family = pairing::Family::of(product_id).ok_or("this receiver does not pair from PeriHub")?;
    let (tx, rx) = mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(false));
    *slot = Some(Running { product_id, commands: tx, cancel: cancel.clone() });
    drop(slot);
    std::thread::Builder::new()
        .name("pairing".into())
        .spawn(move || {
            let emit = |event: PairingEvent| {
                let _ = app.emit("pairing", Progress { product_id, event });
            };
            match pairing::open_receivers(Some(product_id)) {
                Ok((opened, refused)) => match opened.first() {
                    Some(r) => {
                        let mut io = r.io();
                        let mut events = |e: PairingEvent| emit(e);
                        let result = pairing::run(&mut io, family, &rx, &cancel, &mut events);
                        log::info!("pairing on {product_id:04x}: {result:?}");
                    }
                    None => emit(PairingEvent::Failed {
                        error: pairing::PairingError::Io(
                            refused.first().cloned().unwrap_or_else(|| "the receiver is not connected".into()),
                        ),
                    }),
                },
                Err(e) => emit(PairingEvent::Failed { error: pairing::PairingError::Io(e.to_string()) }),
            }
            *running() = None;
        })
        .map_err(|e| {
            *running() = None;
            e.to_string()
        })?;
    Ok(())
}

/// Bolt: pairs the device discovery found.
#[tauri::command]
pub fn receiver_pair_select(device: Discovered) -> Result<(), String> {
    let slot = running();
    let r = slot.as_ref().ok_or("no pairing is running")?;
    r.commands.send(Command::Pair(device)).map_err(|e| e.to_string())
}

/// Ends the running session: the receiver closes its lock or discovery.
#[tauri::command]
pub fn receiver_pair_cancel() {
    if let Some(r) = running().as_ref() {
        r.cancel.store(true, Ordering::SeqCst);
        let _ = r.commands.send(Command::Cancel);
    }
}

/// Unpairs the device in `slot`: it reaches this computer through the receiver again only once paired again.
#[tauri::command]
pub async fn receiver_unpair(product_id: u16, slot: u8) -> Result<(), String> {
    perihub_core::writes::refuse_if_read_only().map_err(|e| e.to_string())?;
    if running().is_some() {
        return Err("a pairing is running".into());
    }
    let family = pairing::Family::of(product_id).ok_or("this receiver does not pair from PeriHub")?;
    tauri::async_runtime::spawn_blocking(move || {
        let (opened, refused) = pairing::open_receivers(Some(product_id)).map_err(|e| e.to_string())?;
        let r = opened.first().ok_or_else(|| refused.first().cloned().unwrap_or_else(|| "not connected".into()))?;
        pairing::unpair(&mut r.io(), family, slot).map_err(|e| e.to_string())?;
        log::info!("unpaired slot {slot} of {product_id:04x}");
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())?
}
