fn main() {
    println!(
        "cargo:rustc-env=COREADI_SHA256=4b6b320f08edcf5d65ed1141399b76a8d9323fee2045c577c5d2f30f35a5dae1"
    );
    #[cfg(target_os = "macos")]
    {
        println!("cargo:rerun-if-env-changed=FERRY_HELPER_SHA256");
        let hash = std::env::var("FERRY_HELPER_SHA256").expect("Use ./build-macos.sh");
        assert!(hash.len() == 64 && hash.bytes().all(|c| c.is_ascii_hexdigit()));
        println!("cargo:rustc-env=HELPER_SHA256={hash}");
    }
    #[cfg(windows)]
    windows_resources();
}

#[cfg(windows)]
fn windows_resources() {
    use sha2::{Digest, Sha256};
    for (file, var, expected) in [
        (
            "../anisette-server.exe",
            "HELPER_SHA256",
            include_str!("helper.sha256").trim(),
        ),
        (
            "../CoreADI-26.x86_64",
            "COREADI_SHA256",
            "4b6b320f08edcf5d65ed1141399b76a8d9323fee2045c577c5d2f30f35a5dae1",
        ),
    ] {
        println!("cargo:rerun-if-changed={file}");
        let bytes = std::fs::read(file).expect("Run build-helper.ps1 first");
        let hash = format!("{:x}", Sha256::digest(bytes));
        assert_eq!(hash, expected, "Unexpected {file}");
        println!("cargo:rustc-env={var}={hash}");
    }
    println!("cargo:rerun-if-changed=icons/icon.ico");
    tauri_winres::WindowsResource::new()
        .set_icon_with_id("icons/icon.ico", "1")
        .set("ProductName", "Ferry")
        .set("FileDescription", "Ferry")
        .compile()
        .expect("Windows SDK resource compiler");
}
