//! The browser's Bluetooth. A page can't scan: the browser shows its own list
//! and hands over only the cutter the user picks there.

use super::{Cancel, Cutter, Device, Transport};
use crate::protocol::{self, Status};
use anyhow::{anyhow, bail, Result};
use futures::future::{select, Either};
use std::future::Future;
use std::pin::pin;
use std::time::Duration;
use tokio::sync::{mpsc, watch};
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;
pub(super) use web_time::Instant;

#[wasm_bindgen(inline_js = r#"
const chosen = new Map();
const BRAVE = "Open brave://flags/#brave-web-bluetooth-api, choose Enabled and restart Brave. Or use Chrome or Edge.";
// Why this browser has no Bluetooth for pages, or nothing when it has.
export function bluetooth_missing() {
  const { bluetooth, userAgent, brave } = navigator;
  if (bluetooth) return;
  if (/iP(hone|ad|od)|Macintosh.*Mobile/.test(userAgent) || (/Macintosh/.test(userAgent) && navigator.maxTouchPoints > 1))
    return "Browsers on iPhone and iPad can’t reach Bluetooth cutters. Use Chrome or Edge on a computer or Android phone.";
  if (brave) return `Brave keeps Bluetooth off for pages. ${BRAVE} On Linux, also enable brave://flags/#enable-web-bluetooth.`;
  if (/Linux/.test(userAgent) && !/Android/.test(userAgent) && /Chrome\//.test(userAgent))
    return "On Linux this browser keeps Bluetooth off for pages. Open chrome://flags/#enable-web-bluetooth, choose Enabled and restart the browser, or use the desktop app.";
  return "This browser can’t reach Bluetooth devices. Use Chrome or Edge on a computer or Android phone, or the desktop app.";
}

export async function bluetooth_choose(service, all) {
  // The browser compares names letter by letter.
  const named = ["CAMEO", "Cameo", "cameo"].map((namePrefix) => ({ namePrefix }));
  const which = all ? { acceptAllDevices: true } : { filters: [{ services: [service] }, ...named] };
  let device;
  try {
    device = await navigator.bluetooth.requestDevice({ ...which, optionalServices: [service] });
  } catch (e) {
    // Brave offers the search but refuses it until a setting is on.
    if (/globally disabled/i.test(e.message))
      throw new Error(navigator.brave ? `Brave keeps Bluetooth off for pages. ${BRAVE}` : "This browser’s settings keep Bluetooth off for pages. Allow it there, or use Chrome or Edge.");
    if (e.name === "NotFoundError" && !(await navigator.bluetooth.getAvailability().catch(() => true)))
      throw new Error("Bluetooth is off or missing. Turn it on in this device’s settings, allow it for the browser and search again.");
    throw e;
  }
  chosen.set(device.id, device);
  return [device.id, device.name ?? ""];
}

export async function bluetooth_open(id, service, write, reply, status, on_reply, on_status, on_gone) {
  const device = chosen.get(id);
  if (!device) throw new Error("Choose the cutter again.");
  let open = true;
  const gone = () => { if (open) { open = false; on_gone(); } };
  device.addEventListener("gattserverdisconnected", gone, { once: true });
  const close = () => { open = false; device.removeEventListener("gattserverdisconnected", gone); device.gatt.disconnect(); };
  const set_up = async () => {
    const server = await device.gatt.connect();
    const parts = await server.getPrimaryService(service).catch((e) => {
      throw e.name === "NotFoundError" ? new Error("This device isn’t a CAMEO 5 Alpha. Search again and pick the cutter.") : e;
    });
    const listen = async (uuid, tell, needed) => {
      const part = await parts.getCharacteristic(uuid);
      if (!part.properties.notify && !part.properties.indicate) {
        if (needed) throw new Error("The CAMEO reply channel cannot send notifications.");
        return;
      }
      part.addEventListener("characteristicvaluechanged", (e) => {
        const v = e.target.value;
        if (open) tell(new Uint8Array(v.buffer, v.byteOffset, v.byteLength).slice());
      });
      await part.startNotifications();
    };
    const out = await parts.getCharacteristic(write);
    await listen(reply, on_reply, true);
    await listen(status, on_status, false);
    return { write: (bytes) => out.writeValueWithResponse(bytes), close };
  };
  // The browser may wait forever for a cutter that is off.
  let timer;
  const late = new Promise((_, no) => { timer = setTimeout(() => no(new Error("The cutter didn’t answer. Check that it’s on and near, then connect again.")), 20_000); });
  try {
    return await Promise.race([set_up(), late]);
  } catch (e) {
    close();
    throw e;
  } finally {
    clearTimeout(timer);
  }
}
export function link_write(link, bytes) { return link.write(bytes); }
export function link_close(link) { link.close(); }

// Browsers slow a hidden page's timers down to one a minute, which would stall
// a cut. A worker's timers keep their pace.
let clock, next = 0;
const waiting = new Map();
export function worker_sleep(ms) {
  if (clock === undefined) {
    try {
      const code = "onmessage = (e) => setTimeout(() => postMessage(e.data[0]), e.data[1])";
      clock = new Worker(URL.createObjectURL(new Blob([code], { type: "text/javascript" })));
      clock.onmessage = (e) => { waiting.get(e.data)?.(); waiting.delete(e.data); };
      clock.onerror = () => { clock = null; for (const done of waiting.values()) done(); waiting.clear(); };
    } catch { clock = null; }
  }
  return new Promise((done) => {
    if (!clock) return setTimeout(done, ms);
    waiting.set(++next, done);
    clock.postMessage([next, ms]);
  });
}
"#)]
extern "C" {
    fn bluetooth_missing() -> Option<String>;
    #[wasm_bindgen(catch)]
    async fn bluetooth_choose(service: &str, all: bool) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(catch)]
    #[allow(clippy::too_many_arguments)]
    async fn bluetooth_open(
        id: &str, service: &str, write: &str, reply: &str, status: &str,
        on_reply: &Closure<dyn FnMut(Vec<u8>)>, on_status: &Closure<dyn FnMut(Vec<u8>)>, on_gone: &Closure<dyn FnMut()>,
    ) -> Result<JsValue, JsValue>;
    fn link_write(link: &JsValue, bytes: Vec<u8>) -> js_sys::Promise;
    fn link_close(link: &JsValue);
    fn worker_sleep(ms: f64) -> js_sys::Promise;
}

fn reason(e: JsValue) -> anyhow::Error {
    let error = e.dyn_ref::<js_sys::Error>();
    match error.map(|e| (String::from(e.name()), String::from(e.message()))) {
        Some((name, _)) if name == "NotFoundError" => anyhow!("No cutter was chosen. Check that Bluetooth is on here and on the cutter, and that no other app or computer is connected to it."),
        Some((name, _)) if name == "SecurityError" => anyhow!("This page isn’t allowed to use Bluetooth. Open Cameo Craft in its own tab."),
        Some((_, message)) => anyhow!("{message}"),
        None => anyhow!("Bluetooth failed."),
    }
}

pub async fn sleep(time: Duration) {
    let _ = JsFuture::from(worker_sleep(time.as_secs_f64() * 1000.0)).await;
}

pub(super) async fn sleep_until(when: Instant) {
    sleep(when.saturating_duration_since(Instant::now())).await;
}

#[derive(Debug)]
pub(super) struct Elapsed;

impl std::fmt::Display for Elapsed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("timed out")
    }
}

impl std::error::Error for Elapsed {}

pub(super) async fn timeout<T>(limit: Duration, work: impl Future<Output = T>) -> Result<T, Elapsed> {
    match select(pin!(work), pin!(sleep(limit))).await {
        Either::Left((done, _)) => Ok(done),
        Either::Right(_) => Err(Elapsed),
    }
}

/// Shows the browser's list. Call this from a click, or the browser refuses.
/// `all` also lists devices that don't look like a cutter, for one that was renamed.
pub async fn discover(all: bool) -> Result<Vec<Device>> {
    if let Some(why) = bluetooth_missing() {
        bail!(why);
    }
    let picked = js_sys::Array::from(&bluetooth_choose(protocol::SERVICE, all).await.map_err(reason)?);
    let text = |i| picked.get(i).as_string().unwrap_or_default();
    let name = Some(text(1)).filter(|name| !name.trim().is_empty()).unwrap_or_else(|| "CAMEO".into());
    Ok(vec![Device { id: text(0), name }])
}

pub(super) struct Link {
    js: JsValue,
    // The page calls these while the link is open.
    _reply: Closure<dyn FnMut(Vec<u8>)>,
    _status: Closure<dyn FnMut(Vec<u8>)>,
    _gone: Closure<dyn FnMut()>,
}

impl Link {
    pub async fn write(&self, data: &[u8]) -> Result<()> {
        JsFuture::from(link_write(&self.js, data.to_vec())).await.map_err(reason)?;
        Ok(())
    }

    pub fn close(&self) {
        link_close(&self.js);
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        self.close();
    }
}

impl Cutter {
    /// Open the cutter the user chose in the browser's list.
    pub async fn connect_id(id: &str, _: u64, verbose: bool) -> Result<Cutter> {
        let (rtx, replies) = mpsc::unbounded_channel();
        let (stx, status) = watch::channel(None);
        // Dropping the sender ends a wait for a reply when the link is gone.
        let rtx = std::rc::Rc::new(std::cell::RefCell::new(Some(rtx)));
        let hang_up = rtx.clone();
        let reply = Closure::new(move |bytes: Vec<u8>| {
            if let Some(tx) = rtx.borrow().as_ref() { let _ = tx.send(bytes); }
        });
        let on_status = Closure::new(move |bytes: Vec<u8>| { let _ = stx.send(Some(Status::parse(&bytes))); });
        let gone = Closure::new(move || { hang_up.borrow_mut().take(); });
        let opening = bluetooth_open(
            id, protocol::SERVICE, protocol::CHAR_WRITE, protocol::CHAR_REPLY, protocol::CHAR_STATUS, &reply, &on_status, &gone,
        );
        let js = opening.await.map_err(reason)?;
        let link = Link { js, _reply: reply, _status: on_status, _gone: gone };
        sleep(Duration::from_millis(500)).await;
        Ok(Cutter { transport: Transport::Web(link), cancel: Cancel::default(), replies, status, verbose })
    }
}
