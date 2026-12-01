use std::collections::HashMap;
use std::path::PathBuf;

fn main() {
    // `@lucide` is lucide-slint's icon set (as in baucord).
    let libraries = HashMap::from([("lucide".to_string(), PathBuf::from(lucide_slint::lib()))]);
    let config = slint_build::CompilerConfiguration::new().with_library_paths(libraries);
    slint_build::compile_with_config("ui/app.slint", config).expect("slint build failed");

    // The icon Explorer, the taskbar and Alt+Tab show for ramble.exe,
    // and its version details. Build scripts run on the host, so the
    // target is read from Cargo, not from `cfg!(windows)`.
    println!("cargo:rerun-if-changed=assets/icon.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/icon.ico")
            .set("ProductName", "Ramble")
            .set("FileDescription", "Ramble")
            .set("CompanyName", "mpwsh");
        res.compile()
            .expect("embed Windows resources (assets/icon.ico)");
    }
}
