//! Puts the icon in the Windows program.

fn main() {
    println!("cargo:rerun-if-changed=../../assets/icon.ico");
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        if let Err(e) = winresource::WindowsResource::new()
            .set_icon("../../assets/icon.ico")
            .compile()
        {
            println!("cargo:warning=program without icon: {e}");
        }
    }
}
