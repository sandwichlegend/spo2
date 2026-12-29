//! Links the Swift that `bundle` compiled. Without it, `cargo check` and `cargo clippy` still work.

fn main() {
    for name in ["SPO2_SWIFT", "SPO2_ENTITLEMENTS"] {
        println!("cargo::rerun-if-env-changed={name}");
    }
    if let Ok(library) = std::env::var("SPO2_SWIFT") {
        println!("cargo::rerun-if-changed={library}");
        println!("cargo::rustc-link-arg-bins={library}");
        // Where iOS keeps Swift itself.
        println!("cargo::rustc-link-arg-bins=-Wl,-rpath,/usr/lib/swift");
        if let Ok(sdk) = std::env::var("SDKROOT") {
            println!("cargo::rustc-link-arg-bins=-L{sdk}/usr/lib/swift");
        }
    }
    // The simulator reads what a program may do from the program itself.
    if let Ok(allowed) = std::env::var("SPO2_ENTITLEMENTS") {
        println!("cargo::rustc-link-arg-bins=-Wl,-sectcreate,__TEXT,__entitlements,{allowed}");
    }
}
