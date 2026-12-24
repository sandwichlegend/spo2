//! Compiles `native/mac.m` and links its frameworks.

fn main() {
    cc::Build::new().file("native/mac.m").flag("-fobjc-arc").extra_warnings(true).compile("mac");
    println!("cargo:rerun-if-changed=native");
    println!("cargo:rustc-link-lib=framework=AppKit");
    println!("cargo:rustc-link-lib=framework=CoreText");
    println!("cargo:rustc-link-lib=framework=IOKit");
    println!("cargo:rustc-link-lib=framework=CoreFoundation");
}
