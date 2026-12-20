fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") { return }
    winresource::WindowsResource::new().set_icon("assets/icon.ico").set("ProductName", "Inkline").set("FileDescription", "Inkline").compile().expect("the Windows icon could not be added");
}
