//! Puts FoleyStudio's icon (and its name and version) into the Windows .exe, for Explorer, the
//! taskbar and the Start menu. The window's own icon is set at run time (main.rs).

fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/icon.ico")
            .set("ProductName", "FoleyStudio")
            .set("FileDescription", "FoleyStudio: cues and sounds against video, for FoleyRec and Blender")
            .set("CompanyName", "FoleyRec");
        if let Err(e) = res.compile() {
            // A missing Windows SDK resource compiler only costs the .exe its icon.
            println!("cargo:warning=no icon in the .exe: {e}");
        }
    }
}
