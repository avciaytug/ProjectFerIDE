//! `feride.exe`'nin simgesi ve sürüm bilgisi (Gezgin, kısayollar, görev çubuğu, "Yüklü uygulamalar", Görev Yöneticisi).

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/feride.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    // Simgenin kaynak numarası 1'dir; `desktop.rs` pencere ve tepsi simgesini oradan yükler.
    winresource::WindowsResource::new()
        .set_icon("assets/feride.ico")
        .set("ProductName", "FerIDE")
        .set("FileDescription", "FerIDE")
        .set("CompanyName", "ProjectFerIDE")
        .set("OriginalFilename", "feride.exe")
        .compile()
        .expect("feride.exe'nin simgesi eklenemedi");
}
