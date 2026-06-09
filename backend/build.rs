fn main() {
    println!("cargo:rustc-link-search=/home/openclaw/.local/lib/python3.12/site-packages/vosk");
    println!("cargo:rustc-link-lib=vosk");
}