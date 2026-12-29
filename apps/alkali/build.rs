fn main() {
    println!("cargo:rerun-if-changed=../../assets/branding/alkali.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_icon();
    }
}

#[cfg(windows)]
fn embed_icon() {
    let mut res = winresource::WindowsResource::new();
    res.set_icon("../../assets/branding/alkali.ico");
    if let Err(e) = res.compile() {
        println!("cargo:warning=failed to embed Windows icon: {e}");
    }
}

#[cfg(not(windows))]
fn embed_icon() {
    // Cross-compiling to Windows from a non-Windows host: winresource
    // needs a Windows resource compiler; the .ico still ships with
    // release artifacts. Native Windows builds embed it above.
    println!("cargo:warning=Windows icon not embedded when cross-compiling");
}
