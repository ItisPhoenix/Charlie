fn main() {
    // Rust test binaries do not inherit Tauri's Windows manifest; activate
    // Common Controls v6 so TaskDialogIndirect imported by the UI stack loads.
    println!(
        "cargo:rustc-link-arg=/MANIFESTDEPENDENCY:type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'"
    );
    tauri_build::build()
}
