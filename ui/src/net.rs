//! Talking to `yard serve`: JSON requests and the state socket.

use std::cell::{Cell, RefCell};

use leptos::prelude::*;
use serde::{Serialize, de::DeserializeOwned};
use wasm_bindgen::{JsCast, JsValue, prelude::Closure};
use wasm_bindgen_futures::JsFuture;
use web_sys::{CloseEvent, MessageEvent, RequestInit, Response, WebSocket};
use yard_model::{Failure, PrintersMessage, ShowMessage};

use crate::store::store;

async fn send(method: &str, url: &str, body: Option<JsValue>, json: bool) -> Result<Response, String> {
    let init = RequestInit::new();
    init.set_method(method);
    if let Some(body) = &body {
        init.set_body(body);
    }
    if json {
        let headers = web_sys::Headers::new().map_err(js_text)?;
        headers.set("content-type", "application/json").map_err(js_text)?;
        init.set_headers(&headers);
    }
    let answer = JsFuture::from(web_sys::window().expect("a window").fetch_with_str_and_init(url, &init)).await.map_err(|_| "Yard is not answering".to_owned())?;
    let answer: Response = answer.unchecked_into();
    if answer.ok() {
        return Ok(answer);
    }
    let text = text_of(&answer).await.unwrap_or_default();
    Err(serde_json::from_str::<Failure>(&text).map(|f| f.error).unwrap_or_else(|_| if text.is_empty() { format!("The server answered {}", answer.status()) } else { text }))
}

fn js_text(v: JsValue) -> String {
    v.as_string().unwrap_or_else(|| format!("{v:?}"))
}

async fn text_of(answer: &Response) -> Result<String, String> {
    let text = JsFuture::from(answer.text().map_err(js_text)?).await.map_err(js_text)?;
    Ok(text.as_string().unwrap_or_default())
}

async fn parsed<T: DeserializeOwned>(answer: Response) -> Result<T, String> {
    serde_json::from_str(&text_of(&answer).await?).map_err(|e| format!("Unexpected answer: {e}"))
}

pub async fn get<T: DeserializeOwned>(url: &str) -> Result<T, String> {
    parsed(send("GET", url, None, false).await?).await
}

pub async fn get_text(url: &str) -> Result<String, String> {
    text_of(&send("GET", url, None, false).await?).await
}

pub async fn get_bytes(url: &str) -> Result<Vec<u8>, String> {
    let answer = send("GET", url, None, false).await?;
    let buffer = JsFuture::from(answer.array_buffer().map_err(js_text)?).await.map_err(js_text)?;
    Ok(js_sys::Uint8Array::new(&buffer).to_vec())
}

fn body(value: &impl Serialize) -> Option<JsValue> {
    Some(JsValue::from_str(&serde_json::to_string(value).expect("requests serialise")))
}

pub async fn post<T: DeserializeOwned>(url: &str, value: &impl Serialize) -> Result<T, String> {
    parsed(send("POST", url, body(value), true).await?).await
}

/// For requests answered with 204, or with something nobody reads.
pub async fn post_only(url: &str, value: &impl Serialize) -> Result<(), String> {
    send("POST", url, body(value), true).await.map(|_| ())
}

pub async fn delete(url: &str) -> Result<(), String> {
    send("DELETE", url, None, false).await.map(|_| ())
}

pub async fn post_empty<T: DeserializeOwned>(url: &str) -> Result<T, String> {
    parsed(send("POST", url, None, false).await?).await
}

pub async fn post_file<T: DeserializeOwned>(url: &str, file: &web_sys::Blob) -> Result<T, String> {
    parsed(send("POST", url, Some(file.clone().into()), false).await?).await
}

pub fn encode(text: &str) -> String {
    js_sys::encode_uri_component(text).into()
}

struct Socket {
    ws: WebSocket,
    _message: Closure<dyn FnMut(MessageEvent)>,
    _close: Closure<dyn FnMut(CloseEvent)>,
}

thread_local! {
    static SOCKET: RefCell<Option<Socket>> = const { RefCell::new(None) };
    /// Whether this page has been connected before.
    static MET: Cell<bool> = const { Cell::new(false) };
    /// Whether a message of this socket that could not be read has already asked for the server's page.
    static ASKED: Cell<bool> = const { Cell::new(false) };
}

/// Where the session keeps the page that was reloaded for a newer one.
const RENEWED: &str = "yard-renewed";

/// The server may be a newer Yard than this page, whose messages the page would not know: takes its page then.
async fn renew() {
    let ours = document().query_selector("link[href$='.wasm']").ok().flatten().and_then(|l| l.get_attribute("href"));
    let (Some(ours), Ok(page)) = (ours, get_text("/").await) else { return };
    let ours = ours.rsplit('/').next().unwrap_or_default();
    if page.contains(ours) {
        return;
    }
    // A reload that brought this same page back, from a cache or another server, would bring it back again and again.
    let session = window().session_storage().ok().flatten();
    if session.as_ref().and_then(|s| s.get_item(RENEWED).ok().flatten()).as_deref() == Some(ours) {
        return;
    }
    if let Some(session) = session {
        let _ = session.set_item(RENEWED, ours);
    }
    let _ = window().location().reload();
}

/// The first key of a JSON object: the small messages have one, which tells them from a state without reading that twice.
fn first_key(text: &str) -> Option<&str> {
    text.trim_start().strip_prefix('{')?.trim_start().strip_prefix('"')?.split('"').next()
}

/// Opens the state socket and keeps it open: after a loss it tries again, first quickly, then every few seconds.
pub fn connect(attempt: u32) {
    let location = web_sys::window().expect("a window").location();
    let scheme = if location.protocol().is_ok_and(|p| p == "https:") { "wss" } else { "ws" };
    let url = format!("{scheme}://{}/ws", location.host().unwrap_or_default());
    let retry = move |attempt: u32| {
        store().connected.set(false);
        set_timeout(move || connect(attempt + 1), std::time::Duration::from_millis((300 * 2_u64.pow(attempt.min(4))).min(4000)));
    };
    let Ok(ws) = WebSocket::new(&url) else { return retry(attempt) };
    let message = Closure::<dyn FnMut(MessageEvent)>::new(move |ev: MessageEvent| {
        let Some(text) = ev.data().as_string() else { return };
        let s = store();
        let read = match first_key(&text) {
            Some("show") => serde_json::from_str::<ShowMessage>(&text).map(|m| s.show(m.show)),
            Some("printers") => serde_json::from_str::<PrintersMessage>(&text).map(|m| crate::printer::take(m.printers)),
            Some("live") => crate::live::watch(&text),
            _ => crate::live::state(text).map(|()| {
                if !s.connected.get_untracked() {
                    if MET.replace(true) {
                        leptos::task::spawn_local(renew());
                    }
                    // The socket only tells what changes from here on.
                    crate::printer::load();
                    s.connected.set(true);
                }
            }),
        };
        // Most likely a newer server, with a message or something in one that this page does not know. Its page is asked for once:
        // whatever else can't be read on this socket is left unread.
        if let Err(e) = read {
            leptos::logging::error!("message: {e}");
            if !ASKED.replace(true) {
                leptos::task::spawn_local(renew());
            }
        }
    });
    // A socket that never opened counts up the wait; one that worked starts over.
    let close = Closure::<dyn FnMut(CloseEvent)>::new(move |_| retry(if store().connected.get_untracked() { 0 } else { attempt }));
    ws.set_onmessage(Some(message.as_ref().unchecked_ref()));
    ws.set_onclose(Some(close.as_ref().unchecked_ref()));
    ASKED.set(false);
    let old = SOCKET.with(|s| s.replace(Some(Socket { ws, _message: message, _close: close })));
    if let Some(old) = old {
        old.ws.set_onmessage(None);
        old.ws.set_onclose(None);
    }
}
