// The Windows icon resource.
use std::env;

fn main() {
    // Windows: the app's icon in the .exe, resource 1, which GPUI loads for its windows.
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rerun-if-changed=../../packaging/windows/sparkcommander.ico");
        let mut resource = winresource::WindowsResource::new();
        resource.set_icon("../../packaging/windows/sparkcommander.ico");
        // The name the taskbar and Task Manager show (else the package's, sc-gui).
        resource.set("FileDescription", "Spark Commander").set("ProductName", "Spark Commander");
        resource.compile().expect("the Windows icon resource");
    }
}
