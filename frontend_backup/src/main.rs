use dioxus::prelude::*;
use dioxus::web::*;
use wasm_bindgen::JsCast;
use web_sys::{Blob, AudioContext, MediaStream, MediaRecorder, HtmlCanvasElement, window, console, MediaStreamTrack};
use gloo_net::websocket::futures::WebSocket;
use urlencoding::encode
use base64::{decode, encode}
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration
use wasm_bindgen_futures::{future_to_promise, spawn_local, sleep};
use wasm_bindgen::JsValue;
use web_sys::RequestInit;
use web_sys::Request;
use web_sys::Window;
use web_sys::console;

// ----- Message types from server -----
#[derive(Debug, Clone, Deserialize, Serialize)]
enum ServerMsg {
    Stt { text: String },
    SttPartial { text: String },
    TtsAudio { data: String }, // base64 encoded wav
}

// ----- App state -----
#[derive(Default)]
struct AppState {
    mic_on: bool,
    transcript: String,
    llm_reply: String,
    ws: Option<WebSocket>,
    audio_context: Option<AudioContext>,
    media_recorder: Option<MediaRecorder>,
    media_stream: Option<MediaStream>,
}

// ----- Component -----
fn App(cx: Scope) -> Element {
    let state = use_ref(cx, || Rc::new(RefCell::new(AppState::default())));

    // ----- Mic toggle -----
    let toggle_mic = {
        let state = state.clone();
        move |_| {
            let mut s = state.borrow_mut();
            if s.mic_on {
                stop_mic(&s);
                s.mic_on = false;
            } else {
                wasm_bindgen_futures::spawn_local(async move {
                    start_mic(&state).await;
                    let mut s = state.borrow_mut();
                    s.mic_on = true;
                });
            }
        }
    };

    // ----- WebSocket receive loop -----
    {
        let state = state.clone();
        use_future(|| {
            let state = state.clone();
            async move {
                loop {
                    // Try to open WS if not already open
                    {
                        let s = state.borrow();
                        if s.ws.is_none() {
                            // drop the borrow before spawning
                            drop(s);
                            let state_clone = state.clone();
                            wasm_bindgen_futures::spawn_local(async move {
                                match WebSocket::open("wss://nina.dazeofthewolf.com/ws/audio").await {
                                    Ok(ws) => {
                                        let mut s = state_clone.borrow_mut();
                                        s.ws = Some(ws);
                                        // start receiving loop
                                        let ws_clone = s.ws.clone().unwrap();
                                        wasm_bindgen_futures::spawn_local(async move {
                                            let mut ws = ws_clone;
                                            while let Ok(msg) = ws.recv().await {
                                                if let Err(_) = msg.as_text() {
                                                    continue;
                                                }
                                                let text = msg.as_text().unwrap();
                                                if let Ok(server_msg) = serde_json::from_str::<ServerMsg>(&text) {
                                                        let mut s = state_clone.borrow_mut();
                                                        match server_msg {
                                                            ServerMsg::Stt { text } => {
                                                                s.transcript = text;
                                                                // after final transcript, call LLM and TTS
                                                                let prompt = text.clone();
                                                                wasm_bindgen_futures::spawn_local(async move {
                                                                    // call /chat
                                                                    let client_req = Request::new_with_str(&format!("/chat?prompt={}", urlencoding::encode(&prompt)))
                                                                        .unwrap();
                                                                    let mut opts = RequestInit::new();
                                                                    opts.method("GET");
                                                                    let request = Request::new_with_str_and_init(&format!("/chat?prompt={}", urlencoding::encode(&prompt)), &opts).unwrap();
                                                                    window().unwrap().fetch_with_request(&request).await.unwrap();
                                                                });
                                                            }
                                                            ServerMsg::SttPartial { text } => {
                                                                s.transcript = text;
                                                            }
                                                            ServerMsg::TtsAudio { data } => {
                                                                // decode base64
                                                                let decoded = base64::decode(&data).unwrap_or_default();
                                                                // play audio
                                                                if let Some(ctx) = &s.audio_context {
                                                                    // create buffer source
                                                                    let buffer = ctx.decode_audio_data_sync(&js_sys::Uint8Array::from(&decoded[..]).into()).unwrap();
                                                                    let source = ctx.create_buffer_source().unwrap();
                                                                    source.set_buffer(Some(&buffer));
                                                                    source.connect_with_audio_node(&ctx.destination()).unwrap();
                                                                    source.start().unwrap();
                                                                }
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        });
                                    }
                                    Err(e) => {
                                        console::error_1(&JsValue::from_str(&format!("WS error: {}", e)));
                                        // retry after a short delay
                                        wasm_bindgen_futures::sleep(Duration::from_millis(2000)).await;
                                    }
                                }
                            });
                        }
                    }
                    // small sleep to avoid busy loop
                    wasm_bindgen_futures::sleep(Duration::from_millis(500)).await;
                }
            }
        });
    }

    // ----- Render -----
    render! {
        div {
            class: "container",
            style: "max-width: 600px; margin: 2rem auto; text-align: center; font-family: sans-serif;",
            h1 { "Nina – Your AI Avatar" }
            div {
                style: "margin: 1rem 0;",
                canvas {
                    id: "threejs",
                    width: "400",
                    height: "300",
                    style: "border: 1px solid #ccc; display: block; margin: 0 auto;",
                }
            }
            div {
                style: "margin: 1rem 0;",
                button {
                    onclick: toggle_mic,
                    style: "padding: 0.5rem 1rem; font-size: 1rem;",
                    "{if state.read().mic_on { \"Stop Listening\" } else { \"Start Listening\" }}"
                }
            }
            div {
                style: "margin-bottom: 1rem;",
                p { style: "font-weight: bold;", "You said: {state.read().transcript}" }
                p { style: "color: #555;", "Nina replies: {state.read().llm_reply}" }
            }
        }
    }
}

// ----- Helper functions -----
fn start_mic(state: &Rc<RefCell<AppState>>) -> impl futures::Future<Output = ()> {
    async move {
        // Request microphone access
        let stream = match web_sys::navigator().media_devices().get_user_media_with_constraints(&web_sys::MediaStreamConstraints::new().audio(&web_sys::MediaTrackConstraints::new())) {
            Ok(s) => s,
            Err(e) => {
                console::error_1(&JsValue::from_str(&format!("mic error: {}", e)));
                return;
            }
        };
        {
            let mut s = state.borrow_mut();
            s.media_stream = Some(stream.clone());
        }

        // Create MediaRecorder
        let recorder = MediaRecorder::new_with_video_and_audio_stream_opt(&stream, None).unwrap();
        recorder.ondataavailable({
            let state_clone = state.clone();
            let closure = Closure::wrap(Box::new(move |e: web_sys::BlobEvent| {
                let data = e.data();
                // convert blob to array buffer and send via WS
                let state_clone = state_clone.clone();
                wasm_bindgen_futures::spawn_local(async move {
                    let array_buf = js_sys::JsFuture::from(data.array_buffer())
                        .await
                        .unwrap()
                        .dyn_into::<js_sys::ArrayBuffer>()
                        .unwrap();
                    let bytes = js_sys::Uint8Array::new(&array_buf).to_vec();
                    if let Some(ws) = &state_clone.borrow().ws {
                        let _ = ws.binary(js_sys::Uint8Array::from(&bytes[..])).await;
                    }
                });
            }) as Box<dyn FnMut(_)>);
            closure.into_js_value().unchecked_ref()
        });
        recorder.start().unwrap();
        {
            let mut s = state.borrow_mut();
            s.media_recorder = Some(recorder);
        }
    }
}

fn stop_mic(state: &Rc<RefCell<AppState>>) {
    let s = state.borrow();
    if let Some(rec) = &s.media_recorder {
        rec.stop().unwrap();
    }
    if let Some(stream) = &s.media_stream {
        // stop all tracks
        let tracks = stream.get_tracks();
        for i in 0..tracks.length() {
            let track = tracks.get(i);
            if let Ok(track) = track.dyn_into::<web_sys::MediaStreamTrack>() {
                track.stop();
            }
        }
    }
    // clear refs
    let mut s = state.borrow_mut();
    s.media_recorder = None;
    s.media_stream = None;
}

// ----- Boot -----
fn main() {
    dioxus::web::launch(App);
}