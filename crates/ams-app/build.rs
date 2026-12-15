fn main() {
    #[cfg(windows)]
    {
        let ico = std::path::Path::new("../../assets/icon.ico");
        if ico.exists() {
            println!("cargo:rerun-if-changed=../../assets/icon.ico");
            let mut res = winresource::WindowsResource::new();
            res.set_icon("../../assets/icon.ico");
            res.set("ProductName", "ams-term");
            res.set("FileDescription", "ams-term — Fast Minimalist AI-Native Terminal & SSH/SFTP Client");
            res.set("CompanyName", "AmsTech");
            let _ = res.compile();
        }
    }
}
