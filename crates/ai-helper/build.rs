//! The library for WebGPU lies next to the program, it should be looked up there as well.

use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    match std::env::var("CARGO_CFG_TARGET_OS").as_deref() {
        Ok("linux") => println!("cargo:rustc-link-arg-bins=-Wl,-rpath,$ORIGIN"),
        Ok("macos") => {
            println!("cargo:rustc-link-arg-bins=-Wl,-rpath,@executable_path");
            // ONNX Runtime asks for the version of macOS with a function that clang adds by itself, but
            // not when Rust calls it.
            let clang = Command::new("clang").arg("--print-resource-dir").output();
            let folder = clang.ok().and_then(|o| String::from_utf8(o.stdout).ok()).unwrap_or_default();
            println!("cargo:rustc-link-arg-bins={}/lib/darwin/libclang_rt.osx.a", folder.trim());
        }
        _ => {}
    }
}
