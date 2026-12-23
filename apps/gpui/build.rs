use std::{env, path::PathBuf, process::Command};

fn main() {
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let lib = "libAmazMeHost.dylib";
    let mut swift = Command::new("xcrun");
    swift
        .args([
            "swiftc",
            "-parse-as-library",
            "-emit-library",
            "-module-name",
            "AmazMeHost",
            "-swift-version",
            "6",
            "-enable-upcoming-feature",
            "NonisolatedNonsendingByDefault",
            "-enable-upcoming-feature",
            "InferIsolatedConformances",
            "-whole-module-optimization",
            "-O",
            "-Xlinker",
            "-install_name",
            "-Xlinker",
            "@rpath/libAmazMeHost.dylib",
            "-o",
        ])
        .arg(out.join(lib));
    // Reuse the reviewed socket and origin checks without linking the SwiftUI app.
    let kit = PathBuf::from("../roam-mac/PiKit/Sources");
    for name in [
        "Pi/Pi",
        "Pi/CommandChannel",
        "Pi/LocalSocket",
        "Page/HostBridgeWire",
        "Page/PageRoute",
        "Page/PageSignIn",
        "Page/Origin",
        "Page/HostBridge",
        "Page/BridgeOutbox",
        "Window/SafeAreas",
        "Logger+Pi",
        "Page/LocalFiles",
        "Page/PageDialogs",
    ] {
        let file = kit.join(format!("{name}.swift"));
        println!("cargo:rerun-if-changed={}", file.display());
        swift.arg(file);
    }
    for file in [
        "bench/Workload.swift",
        "host/Document.swift",
        "host/Workspace.swift",
        "host/Verification.swift",
    ] {
        println!("cargo:rerun-if-changed={file}");
        swift.arg(file);
    }
    assert!(
        swift.status().unwrap().success(),
        "failed to build WebKit host"
    );
    println!("cargo:rustc-link-search=native={}", out.display());
    println!("cargo:rustc-link-lib=dylib=AmazMeHost");
    println!("cargo:rustc-link-arg=-Wl,-rpath,@executable_path/../Frameworks");
    // Make the library discoverable by cargo run and the local bundler.
    std::fs::copy(
        out.join(lib),
        out.ancestors()
            .find(|path| path.ends_with("build"))
            .unwrap()
            .parent()
            .unwrap()
            .join(lib),
    )
    .unwrap();
    println!("cargo:rustc-link-arg=-Wl,-rpath,@executable_path");
}
