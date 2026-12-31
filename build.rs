//! Gives the program for Windows its icon and its name. Elsewhere there is nothing to do.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/brand/xvibecode.ico");
    #[cfg(windows)]
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        winresource::WindowsResource::new()
            .set_icon("assets/brand/xvibecode.ico")
            .set("FileDescription", "Xvibecode")
            .set("ProductName", "Xvibecode")
            .set("CompanyName", "Asztra Systems")
            .set("LegalCopyright", "Copyright 2026 Danny Phung")
            .compile()
            .expect("the resource compiler of the Windows SDK, which comes with the build tools for C++");
    }
}
