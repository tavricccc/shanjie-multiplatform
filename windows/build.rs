fn main() {
    println!("cargo:rerun-if-env-changed=SHANJIE_DIAGNOSTICS_BUILD");
    if std::env::var_os("CARGO_FEATURE_INPUT_DIAGNOSTICS").is_some() {
        println!("cargo:rustc-link-arg-bin=shanjie-diagnostics=/MANIFEST:EMBED");
        println!("cargo:rustc-link-arg-bin=shanjie-diagnostics=/MANIFESTDEPENDENCY:type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'");
    }
    // TaskDialogIndirect only exists in comctl32 v6, which needs a manifest dependency.
    println!("cargo:rustc-link-arg-bin=featherkey-manager=/MANIFEST:EMBED");
    println!(
        "cargo:rustc-link-arg-bin=featherkey-manager=/MANIFESTDEPENDENCY:type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'"
    );
    // The setup stub's extraction progress is a TaskDialog too.
    println!("cargo:rustc-link-arg-bin=featherkey-setup=/MANIFEST:EMBED");
    println!(
        "cargo:rustc-link-arg-bin=featherkey-setup=/MANIFESTDEPENDENCY:type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'"
    );
    println!("cargo:rerun-if-env-changed=SHANJIE_SETUP_RESOURCE");
    if let Ok(resource) = std::env::var("SHANJIE_SETUP_RESOURCE") {
        println!("cargo:rerun-if-changed={resource}");
        println!("cargo:rustc-link-arg-bin=featherkey-setup={resource}");
    }
    println!("cargo:rerun-if-env-changed=SHANJIE_ICON_RESOURCE");
    if let Ok(resource) = std::env::var("SHANJIE_ICON_RESOURCE") {
        println!("cargo:rerun-if-changed={resource}");
        println!("cargo:rustc-link-arg-cdylib={resource}");
    }
    // COM looks these up by name in the DLL. PRIVATE keeps them out of the
    // import library and preserves the undecorated DLL names on x86 and x64.
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        for symbol in [
            "DllCanUnloadNow",
            "DllGetClassObject",
            "DllRegisterServer",
            "DllUnregisterServer",
        ] {
            println!("cargo:rustc-link-arg-cdylib=/EXPORT:{symbol},PRIVATE");
        }
    }
}
