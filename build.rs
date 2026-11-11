//! Compiles the Swift capture helper next to the final binary (target/<profile>/cue-helper).
use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=helper/cuehelper.swift");
    if !cfg!(target_os = "macos") {
        return;
    }
    let out_dir = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"));
    // OUT_DIR is target/<profile>/build/<pkg>-<hash>/out; the profile dir is three levels up.
    let profile_dir = out_dir
        .ancestors()
        .nth(3)
        .expect("profile dir")
        .to_path_buf();
    let bin = profile_dir.join("cue-helper");
    let status = Command::new("swiftc")
        .args([
            "-O",
            "-swift-version",
            "5",
            "-parse-as-library",
            "helper/cuehelper.swift",
            "-o",
        ])
        .arg(&bin)
        .status();
    match status {
        Ok(s) if s.success() => {}
        Ok(s) => println!(
            "cargo:warning=cue-helper failed to compile (swiftc exit {s}); capture will be unavailable"
        ),
        Err(e) => println!("cargo:warning=swiftc not found ({e}); capture will be unavailable"),
    }
}
