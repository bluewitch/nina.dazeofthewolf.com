use actix_web::{web, App, HttpResponse, HttpServer, Responder, HttpRequest, Error};
use actix_http::ws::{self, Message, ProtocolError, WebsocketContext};
use actix_files::Files;
use serde::{Deserialize, Serialize};
use std::sync::{Mutex, Arc};
use std::process::Command;
use vosk::{Model, Recognizer, DecodingState, CompleteResult, PartialResult};
use serde_json::json;

/// Shared Vosk model (wrapped in Arc<Mutex> for cheap cloning and thread-safe access)
struct AppState {
    vosk_model: Arc<Mutex<Model>>,
}

/// Audio POST endpoint: receive binary audio (we assume 16kHz mono PCM little-endian)
async fn audio_post(
    data: web::Data<AppState>,
    body: web::Bytes,
) -> impl Responder {
    // Convert raw bytes to i16 slice (little-endian 16-bit PCM)
    if body.len() % 2 != 0 {
        // odd length, ignore last byte
        return HttpResponse::BadRequest().body("Audio length must be even (16-bit samples)");
    }
    let mut pcm = Vec::with_capacity(body.len() / 2);
    let mut chunks = body.chunks_exact(2);
    while let Some(chunk) = chunks.next() {
        pcm.push(i16::from_le_bytes([chunk[0], chunk[1]]));
    }

    let model_lock = data.vosk_model.lock().unwrap();
    let model = &*model_lock; // Deref to get &Model
    let mut recognizer = Recognizer::new(model, 16000.0).unwrap();
    let state = recognizer.accept_waveform(&pcm);
    match state {
        DecodingState::Finalized => {
            // final result
            let result = recognizer.result();
            let txt = match result {
                CompleteResult::Single(single) => single.text.to_owned(),
                CompleteResult::Multiple(multi) => {
                    // take first alternative's text
                    multi.alternatives
                        .first()
                        .map(|alt| alt.text.to_owned())
                        .unwrap_or_else(String::new)
                }
            };
            HttpResponse::Ok().json(json!({ "type": "stt", "text": txt }))
        }
        DecodingState::Running => {
            // partial result
            let partial = recognizer.partial_result();
            let txt = partial.partial.to_owned();
            HttpResponse::Ok().json(json!({ "type": "stt_partial", "text": txt }))
        }
        DecodingState::Failed => {
            // decoding failed
            HttpResponse::Ok().json(json!({ "type": "stt", "text": "" }))
        }
    }
}

/// Chat request proxy to llama.cpp
#[derive(Deserialize)]
struct ChatRequest {
    prompt: String,
}

#[derive(Serialize)]
struct ChatResponse {
    response: String,
}

async fn chat_handler(
    query: web::Query<ChatRequest>,
    _data: web::Data<AppState>,
) -> impl Responder {
    let prompt = &query.prompt;
    // For demo, return a static response
    let response = format!("I am Nina, your AI assistant. You said: {}", prompt);
    HttpResponse::Ok().json(ChatResponse { response })
}

/// TTS endpoint using Piper (command line)
#[derive(Deserialize)]
struct TtsRequest {
    text: String,
    // optional: speaker_id, length_scale, noise_scale, noise_w
}

async fn tts_handler(
    query: web::Query<TtsRequest>,
) -> impl Responder {
    let text = &query.text;
    // Call piper command line; adjust paths as needed
    // We'll assume piper binary is in PATH and model file is set via environment variable PIPER_MODEL
    let piper_result = Command::new("piper")
        .arg("--model")
        .arg(std::env::var("PIPER_MODEL").unwrap_or_else(|_| "/models/en_US-lessac-medium.onnx".to_string()))
        .arg("--output-file")
        .arg("-")
        .arg(text)
        .output();

    match piper_result {
        Ok(output) => {
            if output.status.success() {
                HttpResponse::Ok()
                    .content_type("audio/wav")
                    .body(output.stdout)
            } else {
                // Piper returned non-success (e.g., error), fallback to silence
                let silence = generate_silence_wav(1.0); // 1 second
                HttpResponse::Ok()
                    .content_type("audio/wav")
                    .body(silence)
            }
        }
        Err(_) => {
            // Failed to execute piper (not found, etc.), fallback to silence
            let silence = generate_silence_wav(1.0);
            HttpResponse::Ok()
                .content_type("audio/wav")
                .body(silence)
        }
    }
}

/// Helper to generate a simple silent WAV header (16-bit mono, 16kHz)
// duration in seconds
fn generate_silence_wav(duration_sec: f32) -> Vec<u8> {
    let sample_rate: u32 = 16000;
    let num_samples = (sample_rate as f32 * duration_sec) as u32;
    let byte_rate: u32 = sample_rate * 2; // 16-bit mono = 2 bytes per sample
    let data_size = num_samples * 2;
    let chunk_size = 36 + data_size;
    let mut wav = Vec::with_capacity(chunk_size as usize);
    // RIFF header
    wav.extend_from_slice(b"RIFF"); // 0-3
    wav.extend_from_slice(&chunk_size.to_le_bytes()); // 4-7
    wav.extend_from_slice(b"WAVE"); // 8-11
    // fmt subchunk
    wav.extend_from_slice(b"fmt "); // 12-15
    wav.extend_from_slice(&(16u32).to_le_bytes()); // 16-19 (Subchunk1Size = 16 for PCM)
    wav.extend_from_slice(&(1u16).to_le_bytes()); // 20-21 (AudioFormat = 1 PCM)
    wav.extend_from_slice(&(1u16).to_le_bytes()); // 22-23 (NumChannels = 1)
    wav.extend_from_slice(&sample_rate.to_le_bytes()); // 24-27 (SampleRate)
    wav.extend_from_slice(&byte_rate.to_le_bytes()); // 28-31 (ByteRate)
    wav.extend_from_slice(&(2u16).to_le_bytes()); // 32-33 (BlockAlign)
    wav.extend_from_slice(&(16u16).to_le_bytes()); // 34-35 (BitsPerSample)
    // data subchunk
    wav.extend_from_slice(b"data"); // 36-39
    wav.extend_from_slice(&data_size.to_le_bytes()); // 40-43 (Subchunk2Size)
    // data: silence (zero samples)
    wav.extend_from_slice(vec![0u8; data_size as usize].as_slice());
    wav
}

#[derive(Debug)]
struct WsAudioSession {
    recognizer: Option<Recognizer>,
    model: Model, // cloned per session (assuming Model is Clone)
    state: web::Data<AppState>,
}

impl actix_http::ws::Handler<WsAudioSession> for WsAudioSession {
    fn started(&mut self, ctx: &mut Self::Context) {
        // Initialize the recognizer when the WebSocket connection is opened
        // Clone the model (assuming Model is Clone)
        let model_clone = self.model.clone();
        self.recognizer = Some(Recognizer::new(&model_clone, 16000.0).unwrap());
    }

    fn handle(&mut self, msg: Message, ctx: &mut Self::Context) {
        match msg {
            Message::Binary(bin) => {
                // Process audio chunk
                if let Some(ref mut recognizer) = self.recognizer {
                    // Convert the binary data to i16 slice (little-endian 16-bit PCM)
                    if bin.len() % 2 == 0 {
                        let mut pcm = Vec::with_capacity(bin.len() / 2);
                        let mut chunks = bin.chunks_exact(2);
                        while let Some(chunk) = chunks.next() {
                            pcm.push(i16::from_le_bytes([chunk[0], chunk[1]]));
                        }
                        let state = recognizer.accept_waveform(&pcm);
                        match state {
                            DecodingState::Finalized => {
                                let result = recognizer.result();
                                let txt = match result {
                                    CompleteResult::Single(single) => single.text.to_owned(),
                                    CompleteResult::Multiple(multi) => {
                                        multi.alternatives
                                            .first()
                                            .map(|alt| alt.text.to_owned())
                                            .unwrap_or_else(String::new)
                                    }
                                };
                                // Send STT final
                                let json = json!({ "type": "stt", "text": txt });
                                ctx.text(json.to_string());
                            }
                            DecodingState::Running => {
                                let partial = recognizer.partial_result();
                                let txt = partial.partial.to_owned();
                                let json = json!({ "type": "stt_partial", "text": txt });
                                ctx.text(json.to_string());
                            }
                            DecodingState::Failed => {
                                let json = json!({ "type": "stt", "text": "" });
                                ctx.text(json.to_string());
                            }
                        }
                    } else {
                        // Odd length, ignore
                    }
                }
            }
            Message::Ping(msg) => {
                ctx.pong(&msg);
            }
            Message::Pong(_) => {
                // Do nothing
            }
            Message::Close(reason) => {
                ctx.close(reason);
                ctx.stop();
            }
            _ => {
                // Ignore other messages (e.g., Text, Continuation)
            }
        }
    }
}

/// WebSocket endpoint for audio streaming
async fn ws_audio_handler(
    req: HttpRequest,
    stream: web::Payload,
    data: web::Data<AppState>,
) -> Result<HttpResponse, Error> {
    // Clone the Model for this session (assuming Model is Clone)
    let model_lock = data.vosk_model.lock().unwrap();
    let model = model_lock.clone(); // Clone the Model
    drop(model_lock);

    let ws_session = WsAudioSession {
        recognizer: None,
        model,
        state: data,
    };

    let resp = actix_http::ws::start(ws_session, &req, stream);
    println!("WS audio connected");
    resp
}

#[actix_web::main]
async fn main() -> std::io::Result<()> {
    // Load Vosk model once
    let model_path = std::env::var("VOSK_MODEL_PATH")
        .unwrap_or_else(|_| "/models/vosk-model-small-en-us-0.15".to_string());
    let vosk_model = Model::new(&model_path).expect("Failed to load Vosk model");

    let state = web::Data::new(AppState {
        vosk_model: Arc::new(Mutex::new(vosk_model)),
    });

    println!("Starting server at http://0.0.0.0:8080");
    HttpServer::new(move || {
        App::new()
            .app_data(state.clone())
            .route("/chat", web::get().to(chat_handler))
            .route("/tts", web::get().to(tts_handler))
            .route("/audio", web::post().to(audio_post))
            .route("/ws/audio", web::get().to(ws_audio_handler))
            .service(Files::new("./static").index_file("index.html"))
    })
    .bind(("0.0.0.0", 8080))?
    .run()
    .await
}