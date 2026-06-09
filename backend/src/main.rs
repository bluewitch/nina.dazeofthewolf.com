use actix_web::{web, App, HttpResponse, HttpServer, Responder};
use actix_web::web::{Data, Bytes};
use actix_files::Files;
use serde::{Deserialize, Serialize};
use std::sync::Mutex;
use std::process::Command;
use vosk::{Model, Recognizer, DecodingState, CompleteResult, PartialResult};

// Shared Vosk model (not thread-safe, we'll wrap in Mutex)
struct AppState {
    vosk_model: Mutex<Model>,
}

// Audio POST endpoint: receive binary audio (we assume 16kHz mono PCM little-endian)
async fn audio_post(
    data: Data<AppState>,
    body: Bytes,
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

    let model = data.vosk_model.lock().unwrap();
    let mut recognizer = Recognizer::new(&model, 16000.0).unwrap();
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
            HttpResponse::Ok().json(serde_json::json!({ "type": "stt", "text": txt }))
        }
        DecodingState::Running => {
            // partial result
            let partial = recognizer.partial_result();
            let txt = partial.partial.to_owned();
            HttpResponse::Ok().json(serde_json::json!({ "type": "stt_partial", "text": txt }))
        }
        DecodingState::Failed => {
            // decoding failed
            HttpResponse::Ok().json(serde_json::json!({ "type": "stt", "text": "" }))
        }
    }
}

// Chat request proxy to llama.cpp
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
    data: Data<AppState>,
) -> impl Responder {
    let prompt = &query.prompt;
    // Try to call local llama.cpp server at http://127.0.0.1:8080/v1/chat/completions
    // If not available, fallback to echo.
    let client = reqwest::Client::new();
    let resp = client
        .post("http://127.0.0.1:8080/v1/chat/completions")
        .json(&serde_json::json!({
            "model": "local-model",
            "messages": [
                { "role": "system", "content": "You are a helpful assistant." },
                { "role": "user", "content": prompt }
            ],
            "temperature": 0.7,
            "max_tokens": 150
        }))
        .send()
        .await;

    match resp {
        Ok(r) => {
            if r.status().is_success() {
                let json: serde_json::Value = r.json().await.unwrap_or_default();
                let text = json["choices"][0]["message"]["content"]
                    .as_str()
                    .unwrap_or("")
                    .to_string();
                HttpResponse::Ok().json(ChatResponse { response: text })
            } else {
                // fallback
                HttpResponse::Ok().json(ChatResponse { response: format!("Echo: {}", prompt) })
            }
        }
        Err(_) => {
            HttpResponse::Ok().json(ChatResponse { response: format!("Echo: {}", prompt) })
        }
    }
}

// TTS endpoint using Piper (command line)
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

// Helper to generate a simple silent WAV header (16-bit mono, 16kHz)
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

#[actix_web::main]
async fn main() -> std::io::Result<()> {
    // Load Vosk model once
    let model_path = std::env::var("VOSK_MODEL_PATH")
        .unwrap_or_else(|_| "/models/vosk-model-small-en-us-0.15".to_string());
    let vosk_model = Model::new(&model_path).expect("Failed to load Vosk model");

    let state = Data::new(AppState {
        vosk_model: Mutex::new(vosk_model),
    });

    println!("Starting server at http://0.0.0.0:8080");
    HttpServer::new(move || {
        App::new()
            .app_data(state.clone())
            .route("/chat", web::get().to(chat_handler))
            .route("/tts", web::get().to(tts_handler))
            .route("/audio", web::post().to(audio_post))
            .service(Files::new("/", "./static").index_file("index.html"))
    })
    .bind(("0.0.0.0", 8080))?
    .run()
    .await
}