fn main() {
    println!("cargo:rerun-if-changed=assets/phonelink-rust.ico");
    if std::path::Path::new("assets/phonelink-rust.ico").exists() {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/phonelink-rust.ico");
        res.set("ProductName", "PhoneLink Rust");
        res.set("FileDescription", "Lightweight Rust Phone Link");
        res.compile().expect("Failed to compile Windows icon resource");
    }
}
