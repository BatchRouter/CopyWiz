fn main() {
    println!("cargo:rerun-if-changed=assets/copywiz.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut resource = winresource::WindowsResource::new();
        resource
            .set_icon("assets/copywiz.ico")
            .set("CompanyName", "BatchRouter")
            .set("ProductName", "CopyWiz")
            .set("FileDescription", "File copying and verification");
        for binary in ["copywiz", "cwz"] {
            resource
                .set("OriginalFilename", &format!("{binary}.exe"))
                .compile_for(binary)
                .unwrap_or_else(|error| {
                    panic!("compile the {binary} Windows icon resource: {error}")
                });
        }
    }
}
