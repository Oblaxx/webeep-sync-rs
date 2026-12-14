fn main() {
    slint_build::compile_with_config(
        "ui/app.slint",
        slint_build::CompilerConfiguration::new().with_style("material".into()),
    )
    .expect("slint build");

    // Windows: embed the app icon, version info and the application manifest.
    #[cfg(windows)]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("../../packaging/icons/icon.ico")
            .set("ProductName", "WeBeep Sync")
            .set("FileDescription", "WeBeep Sync")
            .set("CompanyName", "PoliNetwork")
            .set("LegalCopyright", "GPL-3.0")
            .set_manifest_file("../../packaging/windows/webeep-sync.exe.manifest");
        res.compile().expect("embed Windows resources");
    }
}
