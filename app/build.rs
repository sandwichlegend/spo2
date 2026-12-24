//! Builds the Blood engine as a static library and the C shim beside it, then links both.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::{env, fs};

fn main() {
    let engine = Path::new(env!("CARGO_MANIFEST_DIR")).join("../engine");
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("cargo sets OUT_DIR"));

    for entry in fs::read_dir(&engine).expect("engine/ exists").flatten() {
        if entry.path().extension().is_some_and(|e| e == "blood") {
            println!("cargo:rerun-if-changed={}", entry.path().display());
        }
    }
    println!("cargo:rerun-if-changed={}", engine.join("shim/apple.c").display());
    println!("cargo:rerun-if-env-changed=BLOOD");

    // The installer puts Blood in ~/.blood/bin without adding it to PATH.
    let blood = env::var_os("BLOOD").map(PathBuf::from).unwrap_or_else(|| {
        let home = PathBuf::from(env::var_os("HOME").unwrap_or_default()).join(".blood/bin/blood");
        if home.exists() { home } else { "blood".into() }
    });
    let built = Command::new(&blood)
        .current_dir(&engine)
        .args(["build", ".", "--emit", "staticlib", "-o"])
        .arg(out.join("libengine.a"))
        .status();
    match built {
        Ok(status) if status.success() => {}
        Ok(status) => panic!("`blood build` failed: {status}"),
        Err(e) => panic!("can't run {}: {e}. Install Blood, or set BLOOD to its path", blood.display()),
    }

    println!("cargo:rustc-link-search=native={}", out.display());
    println!("cargo:rustc-link-lib=static=engine");
    // After the engine, which calls into it.
    cc::Build::new().file(engine.join("shim/apple.c")).std("c11").extra_warnings(true).compile("shim");
    cc::Build::new().file("native/mac.m").flag("-fobjc-arc").extra_warnings(true).compile("mac");
    cc::Build::new().file("native/proc.c").std("c11").extra_warnings(true).compile("proc");
    println!("cargo:rerun-if-changed=native");
    println!("cargo:rustc-link-lib=framework=AppKit");
    println!("cargo:rustc-link-lib=framework=CoreText");
    println!("cargo:rustc-link-lib=framework=IOKit");
    println!("cargo:rustc-link-lib=framework=CoreFoundation");
    println!("cargo:rustc-link-lib=dylib=IOReport");
}
