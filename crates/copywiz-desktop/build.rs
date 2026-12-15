fn main() {
    let icon = "../copywiz-cli/assets/copywiz.ico";
    println!("cargo:rerun-if-changed={icon}");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        winresource::WindowsResource::new()
            .set_icon(icon)
            .set("FileDescription", "CopyWiz desktop")
            .compile()
            .expect("embed the CopyWiz application icon");
    }
}
