/// Generate the native resources and validate Tauri's configuration at build time.
fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        let path = "src/workspace/notifications/macos.m";
        println!("cargo:rerun-if-changed={path}");
        cc::Build::new()
            .file(path)
            .flag("-fobjc-arc")
            .flag("-fblocks")
            .compile("zonecode_notifications");
        println!("cargo:rustc-link-lib=framework=UserNotifications");
    }
    tauri_build::build();
}
