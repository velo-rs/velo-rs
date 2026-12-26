fn main() {
    assert!(std::path::Path::new("ota.pub").exists(), "firmware/ota.pub is missing: make your own keys first, with `cargo run --release -p ota keygen`");
    embuild::espidf::sysenv::output();
    // See `journal.rs`: a crash is written down before the system deals with it.
    println!("cargo:rustc-link-arg=-Wl,--wrap=esp_panic_handler");
}
