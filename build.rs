fn main() {
    println!("cargo:rerun-if-changed=assets/app.manifest");
    println!("cargo:rerun-if-changed=assets/icon.ico");
    println!("cargo:rerun-if-changed=assets/icon_cleaning.ico");

    let version = std::env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "0.1.0".into());
    let mut res = winresource::WindowsResource::new();
    res.set_icon_with_id("assets/icon.ico", "1");
    res.set_icon_with_id("assets/icon_cleaning.ico", "2");
    res.set_manifest_file("assets/app.manifest");
    res.set("ProductName", "DalbearCleaner");
    res.set("FileDescription", "DalbearCleaner");
    res.set("ProductVersion", &version);
    res.set("FileVersion", &format!("{version}.0"));
    res.set("LegalCopyright", "Copyright (c) 2026 DalbearCleaner");
    res.compile_for("DalbearCleaner")
        .expect("failed to compile Windows resources");
}
