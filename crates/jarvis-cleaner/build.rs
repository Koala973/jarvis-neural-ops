use std::{env, path::PathBuf, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=src/remove_at.c");
    if env::var_os("CARGO_CFG_UNIX").is_none() {
        return;
    }
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let obj = out.join("remove_at.o");
    let mut cc = Command::new(env::var_os("CC").unwrap_or_else(|| "cc".into()));
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        let arch = match env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
            Ok("aarch64") => "arm64",
            Ok("x86_64") => "x86_64",
            other => panic!("unsupported macOS arch: {other:?}"),
        };
        cc.args(["-arch", arch]);
    }
    assert!(cc
        .args([
            "-O2",
            "-fPIC",
            "-Wall",
            "-Wextra",
            "-c",
            "src/remove_at.c",
            "-o"
        ])
        .arg(&obj)
        .status()
        .expect("compile remove_at.c")
        .success());
    assert!(
        Command::new(env::var_os("AR").unwrap_or_else(|| "ar".into()))
            .arg("rcs")
            .arg(out.join("libjarvis_remove_at.a"))
            .arg(obj)
            .status()
            .expect("archive remove_at.o")
            .success()
    );
    println!("cargo:rustc-link-search=native={}", out.display());
    println!("cargo:rustc-link-lib=static=jarvis_remove_at");
}
