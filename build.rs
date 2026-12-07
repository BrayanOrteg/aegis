//! On Windows, the programs' icon and name (Task Manager, the taskbar).

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/aegis.ico");
    #[cfg(windows)]
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        let mut r = winresource::WindowsResource::new();
        r.set_icon("assets/aegis.ico");
        r.set("FileDescription", "aegis");
        r.set("ProductName", "aegis");
        r.compile().expect("the icon needs windres or rc.exe");
    }
}
