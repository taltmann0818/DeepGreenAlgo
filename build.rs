fn main() {
    println!("cargo:rerun-if-changed=ui/deepgreen.ico");
    #[cfg(target_os = "windows")]
    {
        if std::path::Path::new("ui/deepgreen.ico").exists() {
            let mut res = winresource::WindowsResource::new();
            res.set_icon("ui/deepgreen.ico");
            let _ = res.compile();
        }
    }
}
