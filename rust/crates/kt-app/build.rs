use std::ffi::OsStr;
use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=CARGO_MANIFEST_DIR");

    let manifest_dir = std::env::var_os("CARGO_MANIFEST_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")));
    let crate_version =
        std::env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "1.0.0".to_owned());
    println!("cargo:rustc-env=KT_APP_VERSION={crate_version}");

    if std::env::var_os("CARGO_CFG_TARGET_OS").as_deref() == Some(OsStr::new("windows")) {
        let mut res = winresource::WindowsResource::new();
        let icon_path = manifest_dir
            .join("..")
            .join("..")
            .join("..")
            .join("assets")
            .join("icons")
            .join("app.ico");
        if icon_path.is_file() {
            println!("cargo:rerun-if-changed={}", icon_path.display());
            res.set_icon(&icon_path.to_string_lossy());
        }

        res.set("ProductName", "KompasTeyvat");
        res.set(
            "FileDescription",
            "KompasTeyvat - Overlay Peta & Minimap Genshin Impact",
        );
        res.set("OriginalFilename", "KompasTeyvat.exe");
        res.set("InternalName", "KompasTeyvat");

        if let Err(err) = res.compile() {
            println!("cargo:warning=skipping Windows resource embedding: {err}");
        }
    }
}
