use std::{env, path::PathBuf, process::Command};

fn output(command: &mut Command) -> String {
    let result = command.output().expect("failed to run Apple toolchain");
    assert!(
        result.status.success(),
        "{command:?} failed: {}",
        String::from_utf8_lossy(&result.stderr)
    );
    String::from_utf8(result.stdout)
        .expect("toolchain path is not UTF-8")
        .trim()
        .to_owned()
}

fn macos_version(value: &str) -> (u32, u32, u32) {
    let mut parts = value
        .split('.')
        .map(|part| part.parse().expect("invalid macOS deployment target"));
    (
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
    )
}

fn build_macos_native() {
    println!("cargo:rerun-if-changed=native/TouchID.swift");
    println!("cargo:rerun-if-changed=native/SessionLock.swift");
    println!("cargo:rerun-if-env-changed=MACOSX_DEPLOYMENT_TARGET");
    println!("cargo:rerun-if-env-changed=DEVELOPER_DIR");
    println!("cargo:rerun-if-env-changed=SDKROOT");

    // Rust and Swift must have the same architecture, also when building Intel
    // binaries from Apple Silicon (or the other way around).
    let target = env::var("CARGO_CFG_TARGET_ARCH").expect("missing Cargo target architecture");
    let (arch, minimum) = match target.as_str() {
        "aarch64" => ("arm64", (11, 0, 0)),
        "x86_64" => ("x86_64", (10, 15, 0)),
        _ => panic!("unsupported macOS architecture: {target}"),
    };
    let version = env::var("MACOSX_DEPLOYMENT_TARGET")
        .map(|value| macos_version(&value).max(minimum))
        .unwrap_or(minimum);
    let swift_target = format!("{arch}-apple-macosx{}.{}.{}", version.0, version.1, version.2);
    let swiftc = PathBuf::from(output(
        Command::new("xcrun").args(["--sdk", "macosx", "--find", "swiftc"]),
    ));
    let sdk = PathBuf::from(output(Command::new("xcrun").args([
        "--sdk",
        "macosx",
        "--show-sdk-path",
    ])));
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("missing Cargo output path"));
    let archive = out.join("libpassmanager_touch_id.a");
    let swift_path = swiftc
        .parent()
        .expect("swiftc has no parent")
        .join("../lib/swift/macosx");

    let status = Command::new(&swiftc)
        .args(["-target", &swift_target, "-sdk"])
        .arg(&sdk)
        .arg("-module-cache-path")
        .arg(out.join("swift-module-cache"))
        .args([
            "-emit-library",
            "-static",
            "-parse-as-library",
            "-O",
            "-module-name",
            "PassmanagerTouchID",
        ])
        .args(["-o"])
        .arg(archive)
        .arg("native/TouchID.swift")
        .arg("native/SessionLock.swift")
        .status()
        .expect("failed to compile the macOS integrations");
    assert!(status.success(), "macOS integrations failed to build");
    println!("cargo:rustc-link-search=native={}", out.display());
    println!("cargo:rustc-link-search=native={}", swift_path.display());
    println!("cargo:rustc-link-search=native={}", sdk.join("usr/lib/swift").display());
    println!("cargo:rustc-link-lib=static=passmanager_touch_id");
    // The Swift object also links the SDK's crypto, authentication and runtime
    // libraries automatically. On macOS their runtime location is /usr/lib/swift.
    println!("cargo:rustc-link-arg=-Wl,-rpath,/usr/lib/swift");
}

fn main() {
    // Контекст приложения (в нём ACL для тестов) подтягивает frontendDist.
    // Если фронтенд ещё не собран (голый cargo test), достаточно пустой папки.
    let dist = std::path::Path::new("../dist");
    if !dist.exists() {
        let _ = std::fs::create_dir_all(dist);
    }
    // In particular, a Windows target on a macOS host must skip Swift and its
    // framework linkage completely.
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        build_macos_native();
    }
    tauri_build::build()
}
