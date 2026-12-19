fn main() {
    let mut res = winresource::WindowsResource::new();
    res.set_icon("../assets/phonelink-rust.ico");
    res.set("ProductName", "PhoneLink Rust Setup");
    res.set("FileDescription", "PhoneLink Rust Installer (Desktop App + WinRust Side Pane)");
    let _ = res.compile();
}
