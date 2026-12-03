fn main() {
    // Windows gives the main thread 1 MB. GPUI lays out and paints recursively,
    // and unoptimized frames are large, so a debug build of the full window
    // (sidebar, nested views, layers) overflows it. Reserve 8 MB.
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg-bins=/STACK:8388608");
    }
}
