//! Windows gives a program's main thread a 1 MiB stack; Linux and macOS give
//! 8 MiB. The CLI runs each command's future on the main thread
//! (`block_on`), and the largest of them overflow 1 MiB in a debug build.
//! Reserve 8 MiB on Windows too, so every platform behaves the same.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    const STACK: u32 = 8 * 1024 * 1024;
    match std::env::var("CARGO_CFG_TARGET_ENV").as_deref() {
        Ok("msvc") => println!("cargo:rustc-link-arg-bin=seedpipe=/STACK:{STACK}"),
        // MinGW and LLVM-MinGW linkers (windows-gnu, windows-gnullvm).
        _ => println!("cargo:rustc-link-arg-bin=seedpipe=-Wl,--stack,{STACK}"),
    }
}
