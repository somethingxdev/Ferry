fn main() {
    #[cfg(target_os = "macos")]
    {
        println!("cargo:rerun-if-changed=src/anisette.m");
        println!("cargo:rustc-link-lib=framework=Foundation");
        cc::Build::new()
            .file("src/anisette.m")
            .flag("-fobjc-arc")
            .flag("-fobjc-exceptions")
            .compile("ferry_anisette");
    }
    #[cfg(windows)]
    windows_resources();
}

#[cfg(windows)]
fn windows_resources() {
    use sha2::{Digest, Sha256};
    println!(
        "cargo:rustc-env=COREADI_SHA256=4b6b320f08edcf5d65ed1141399b76a8d9323fee2045c577c5d2f30f35a5dae1"
    );
    let file = "../anisette-server.exe";
    println!("cargo:rerun-if-changed={file}");
    let bytes = std::fs::read(file).expect("Run build-helper.ps1 first");
    let hash = format!("{:x}", Sha256::digest(bytes));
    assert_eq!(
        hash,
        include_str!("helper.sha256").trim(),
        "Unexpected helper"
    );
    println!("cargo:rustc-env=HELPER_SHA256={hash}");
    println!("cargo:rerun-if-changed=icons/icon.ico");
    tauri_winres::WindowsResource::new()
        .set_icon_with_id("icons/icon.ico", "1")
        .set("ProductName", "Ferry")
        .set("FileDescription", "Ferry")
        .compile()
        .expect("Windows SDK resource compiler");
}
