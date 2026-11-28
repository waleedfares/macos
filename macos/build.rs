fn main() {
    println!("cargo:rerun-if-changed=native/app.m");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        cc::Build::new()
            .file("native/app.m")
            .flag("-fobjc-arc")
            .flag("-fblocks")
            .compile("question_solver_app");
        for framework in [
            "AppKit",
            "ApplicationServices",
            "CoreFoundation",
            "CoreGraphics",
            "Foundation",
            "ScreenCaptureKit",
        ] {
            println!("cargo:rustc-link-lib=framework={framework}");
        }
    }
}
