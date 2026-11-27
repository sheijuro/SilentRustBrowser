fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=Cargo.toml");
    println!("cargo:rerun-if-changed=assets/silent.ico");
    let version = env!("CARGO_PKG_VERSION");
    winresource::WindowsResource::new()
        .set_icon("assets/silent.ico")
        .set("ProductName", "Silent")
        .set("FileDescription", "Silent")
        .set("Comments", "Lightweight Web Browser")
        .set("CompanyName", "sheijuro")
        .set("LegalCopyright", "Copyright (C) 2026 sheijuro")
        .set("OriginalFilename", "silent.exe")
        .set("FileVersion", version)
        .set("ProductVersion", version)
        .compile()
        .expect("Silent Windows resources");
}
