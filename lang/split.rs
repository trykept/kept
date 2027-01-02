// Used by the build scripts. Hands each window the files of this folder in the way Slint wants them.

/// A folder with every language, for a package of this name.
fn languages(package: &str) -> std::path::PathBuf {
    let from = std::path::Path::new("../../lang");
    println!("cargo:rerun-if-changed={}", from.display());
    let to = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap()).join("lang");
    let _ = std::fs::remove_dir_all(&to);
    for file in std::fs::read_dir(from).unwrap().map(|e| e.unwrap().path()) {
        if file.extension().is_some_and(|e| e == "po") {
            let dir = to.join(file.file_stem().unwrap()).join("LC_MESSAGES");
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::copy(&file, dir.join(format!("{package}.po"))).unwrap();
        }
    }
    to
}
