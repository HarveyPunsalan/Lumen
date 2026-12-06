fn main() {
    tauri_build::build();

    // Command Line Tools keeps the Swift runtime here; the linker does not
    // look there, and screencapturekit's bridge objects need it.
    let swift = "/Library/Developer/CommandLineTools/usr/lib/swift/macosx";
    if std::path::Path::new(swift).is_dir() {
        println!("cargo:rustc-link-search=native={swift}");
    }
}
