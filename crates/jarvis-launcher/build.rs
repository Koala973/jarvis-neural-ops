fn main() {
    println!("cargo:rerun-if-changed=macos/jarvis_host.m");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }

    let out_dir = std::path::PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"));
    let obj = out_dir.join("jarvis_host.o");
    let lib = out_dir.join("libjarvis_host.a");
    let arch = match std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
        Ok("aarch64") => "arm64",
        Ok("x86_64") => "x86_64",
        other => panic!("unsupported macOS arch: {other:?}"),
    };
    let min_ver =
        std::env::var("MACOSX_DEPLOYMENT_TARGET").unwrap_or_else(|_| "13.0".to_string());

    let status = std::process::Command::new("/usr/bin/clang")
        .args([
            "-c",
            "-fobjc-arc",
            "-O2",
            "-Wall",
            "-Wextra",
            "-arch",
            arch,
            &format!("-mmacosx-version-min={min_ver}"),
            "macos/jarvis_host.m",
            "-o",
        ])
        .arg(&obj)
        .status()
        .expect("failed to invoke /usr/bin/clang");
    assert!(status.success(), "clang failed compiling macos/jarvis_host.m");

    let status = std::process::Command::new("/usr/bin/ar")
        .args(["rcs"])
        .arg(&lib)
        .arg(&obj)
        .status()
        .expect("failed to invoke /usr/bin/ar");
    assert!(status.success(), "ar failed archiving libjarvis_host.a");

    println!("cargo:rustc-link-search=native={}", out_dir.display());
    println!("cargo:rustc-link-lib=static=jarvis_host");
    println!("cargo:rustc-link-lib=framework=Cocoa");
    println!("cargo:rustc-link-lib=framework=WebKit");
}
