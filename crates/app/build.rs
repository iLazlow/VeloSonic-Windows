fn main() {
    windows_reactor_setup::as_self_contained();

    // Icon and version details of the executable. The manifest comes from the call above.
    println!("cargo:rerun-if-changed=assets/velosonic.ico");
    winresource::WindowsResource::new()
        .set_icon("assets/velosonic.ico")
        .set("ProductName", "VeloSonic")
        .set("FileDescription", "VeloSonic")
        .compile()
        .expect("resources");
}
