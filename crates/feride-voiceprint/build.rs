//! Ağırlıklar (`model/ses-izi.bin`) yoksa paket yine derlenir; o derlemede ses ayırma kapalıdır ve arayüzde görünmez.

fn main() {
    println!("cargo:rustc-check-cfg=cfg(no_model)");
    if !std::path::Path::new("model/ses-izi.bin").exists() {
        println!("cargo:rustc-cfg=no_model");
        println!("cargo:warning=model/ses-izi.bin yok: ses ayırma bu derlemede kapalı (bkz. scripts/ses_izi_modeli.py)");
    }
}
