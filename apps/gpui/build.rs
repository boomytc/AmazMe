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
    println!("cargo:rerun-if-changed=host/Composer.swift");
    swift.arg("host/Composer.swift");
    println!("cargo:rerun-if-changed=host/Surface.swift");
    swift.arg("host/Surface.swift");
    println!("cargo:rerun-if-changed=host/TerminalStyle.swift");
    swift.arg("host/TerminalStyle.swift");
    println!("cargo:rerun-if-changed=host/RequestForm.swift");
    swift.arg("host/RequestForm.swift");
    assert!(
        swift.status().unwrap().success(),
        "failed to build AppKit composer"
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
