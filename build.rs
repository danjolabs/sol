fn main() {
    // Windows gives the main thread 1 MB, which GPUI's recursive layout and
    // paint overflow in a debug build.
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg-bins=/STACK:8388608");

        // gpui-kit builds GPUI with `windows-manifest-provided-by-host`, so the
        // exe embeds its own manifest (Common Controls v6, per-monitor DPI);
        // without it the process doesn't start.
        let manifest = std::path::Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap())
            .join("resources/windows/sol.manifest.xml");
        println!("cargo:rerun-if-changed={}", manifest.display());
        println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
        println!(
            "cargo:rustc-link-arg-bins=/MANIFESTINPUT:{}",
            manifest.display()
        );
    }
}
