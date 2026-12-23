fn main() {
    println!("cargo::rerun-if-changed=assets/icon.ico");
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/icon.ico").set("ProductName", "Hamburger Helper").set("FileDescription", "Hamburger Helper");
        // Only the icon and file details come from here, so a missing resource compiler isn't fatal.
        if let Err(e) = res.compile() {
            println!("cargo::warning=no app icon: {e}");
        }
    }
}
