fn main() {
    println!("cargo:rerun-if-changed=assets/lupa.ico");
    #[cfg(windows)]
    if let Err(err) = winresource::WindowsResource::new()
        .set_icon("assets/lupa.ico")
        .set("ProductName", "Lupa")
        .compile()
    {
        println!("cargo:warning=sin icono en el ejecutable: {err}");
    }
}
