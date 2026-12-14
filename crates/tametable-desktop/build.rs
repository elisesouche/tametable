fn main() {
    // The embedded UI is `web/dist`; rebuild when it changes.
    println!("cargo:rerun-if-changed=../../web/dist");
    tauri_build::build()
}
