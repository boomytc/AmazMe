use std::{env, path::PathBuf, process::Command};

fn main() {
    build_host(
        "AmazMePage",
        &[
            "plugin/PluginPage.swift",
            "../roam-mac/PiKit/Sources/Pi/Pi.swift",
            "../roam-mac/PiKit/Sources/Logger+Pi.swift",
            "../roam-mac/PiKit/Sources/Page/Downloads.swift",
            "../roam-mac/PiKit/Sources/Page/HostBridge.swift",
            "../roam-mac/PiKit/Sources/Page/BridgeOutbox.swift",
            "../roam-mac/PiKit/Sources/Page/PageDialogs.swift",
            "../roam-mac/PiKit/Sources/Page/LocalFiles.swift",
            "../roam-mac/PiKit/Sources/Pi/CommandChannel.swift",
            "../roam-mac/PiKit/Sources/Pi/LocalSocket.swift",
            "../roam-mac/PiKit/Sources/Page/Origin.swift",
            "../roam-mac/PiKit/Sources/Page/PagePointer.swift",
            "../roam-mac/PiKit/Sources/Page/PageRoute.swift",
            "../roam-mac/PiKit/Sources/Page/PageSignIn.swift",
            "../roam-mac/PiKit/Sources/Page/HostBridgeWire.swift",
            "../roam-mac/PiKit/Sources/Window/SafeAreas.swift",
        ],
    );
    if env::var_os("CARGO_FEATURE_NATIVE_PROBE").is_some() {
        build_host(
            "AmazMeHost",
            &[
                "host/Composer.swift",
                "host/Surface.swift",
                "host/TerminalStyle.swift",
                "host/RequestForm.swift",
            ],
        );
    }
    println!("cargo:rustc-link-arg=-Wl,-rpath,@executable_path/../Frameworks");
    println!("cargo:rustc-link-arg=-Wl,-rpath,@executable_path");
}
fn build_host(name: &str, sources: &[&str]) {
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let lib = format!("lib{name}.dylib");
    let mut swift = Command::new("xcrun");
    swift
        .args([
            "swiftc",
            "-parse-as-library",
            "-emit-library",
            "-module-name",
            name,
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
            &format!("@rpath/{lib}"),
            "-o",
        ])
        .arg(out.join(&lib));
    for source in sources {
        println!("cargo:rerun-if-changed={source}");
        swift.arg(source);
    }
    assert!(swift.status().unwrap().success(), "failed to build {name}");
    println!("cargo:rustc-link-search=native={}", out.display());
    // Make the library discoverable by cargo run and the local bundler.
    std::fs::copy(
        out.join(&lib),
        out.ancestors()
            .find(|path| path.ends_with("build"))
            .unwrap()
            .parent()
            .unwrap()
            .join(&lib),
    )
    .unwrap();
}
