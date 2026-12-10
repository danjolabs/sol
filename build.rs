fn main() {
    // Windows gives the main thread 1 MB. GPUI lays out and paints recursively,
    // and unoptimized frames are large, so a debug build of the full window
    // (sidebar, nested views, layers) overflows it. Reserve 8 MB.
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg-bins=/STACK:8388608");

        // gpui-shell builds GPUI with `windows-manifest-provided-by-host`, so
        // the exe brings the manifest (Common Controls v6, per-monitor DPI).
        // Without it the process fails to start with STATUS_ENTRYPOINT_NOT_FOUND.
        let manifest = std::path::Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap())
            .join("resources/windows/sol.manifest.xml");
        println!("cargo:rerun-if-changed={}", manifest.display());
        println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
        println!("cargo:rustc-link-arg-bins=/MANIFESTINPUT:{}", manifest.display());
    }
}
