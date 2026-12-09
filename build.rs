fn main() {
    #[cfg(windows)]
    {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/discforge.ico");
        res.set("ProductName", "Discforge CP");
        res.set("FileDescription", "Discforge CP - masterizzatore ISO e dischi dati");
        res.set("LegalCopyright", "MIT");
        if let Err(e) = res.compile() {
            println!("cargo:warning=icona non aggiunta all'eseguibile: {e}");
        }
    }
}
