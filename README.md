# Nina Avatar

A Rust-based AI avatar featuring speech-to-text (Vosk), LLM chat (llama.cpp or similar), and text-to-speech (Piper), with a Dioxus frontend for interactive voice communication.

## Project Structure

- `backend/` – Actix‑Web server handling STT, LLM proxy, TTS, and serving static files.
- `frontend/` – Dioxus web application (compiled to WASM) that captures microphone input, talks to the backend via WebSocket, and renders the avatar.
- `projects/www/*` – Static sites served by Caddy for other sub‑domains.

## Prerequisites

- Rust (stable) + `cargo`
- `cargo-dioxus` (for building the frontend) – install with `cargo install dioxus-cli`
- Vosk model (English) – download from https://alphacephei.com/vosk/models and unpack to `/models/vosk-model-small-en-us-0.15` (or set `VOSK_MODEL_PATH`).
- Piper TTS binary – install from https://github.com/rhasspy/piper and place a model file (e.g., `en_US-lessac-medium.onnx`) in `/models/` (or set `PIPER_MODEL`).
- (Optional) Llama‑CPP server running locally on port 8081 (or adjust the proxy in `backend/src/main.rs`).

## Build & Run

### Backend

```bash
cd backend
# Set model paths (adjust if you placed them elsewhere)
export VOSK_MODEL_PATH=/models/vosk-model-small-en-us-0.15
export PIPER_MODEL=/models/en_US-lessac-medium.onnx
cargo build --release
./target/release/nina_backend   # runs on http://0.0.0.0:8080
```

### Frontend

```bash
cd frontend
cargo dioxus build --release   # generates WASM + JS in target/dioxus/release/
# Copy the generated files to the location served by the backend:
# The backend currently serves static files from backend/static/
# You can either:
#   1. Change Caddy to point to frontend/public (or frontend/target/dioxus/release)
#   2. Copy the files manually:
cp target/dioxus/release/* backend/static/
# Then restart the backend so it serves the new assets.
```

### Serving with Caddy

The provided `Caddyfile` (in `misc/caddy/Caddyfile`) already proxies `/chat*`, `/tts*`, `/audio*`, and `/ws/audio` to the backend on port 8080, and serves static files from `backend/static/` for `nina.dazeofthewolf.com`.

After building the frontend and copying the assets to `backend/static/`, restart Caddy:

```bash
caddy reload   # or restart the service
```

Open https://nina.dazeofthewolf.com in a browser, grant microphone permission, and start interacting.

## License

This project is licensed under the MIT License – see the `LICENSE` file for details.

## Acknowledgments

- Vosk for offline speech recognition
- Piper for fast TTS
- Dioxus for the Rust frontend framework
- Actix‑Web for the backend