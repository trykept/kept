#![windows_subsystem = "windows"]

#[cfg(windows)]
mod picture;
#[cfg(windows)]
mod scene;
#[cfg(windows)]
mod uninstall;
#[cfg(windows)]
mod wizard;

slint::include_modules!();

/// The installer carries Kept's files. The same program without them removes Kept.
#[cfg(windows)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let places = kept_setup::install::Places::find().ok_or("Windows did not say where programs are kept")?;
    match kept_setup::package::Package::open(&std::env::current_exe()?)? {
        // Kept starts a newer installer this way, and no window is shown.
        Some(mut package) if std::env::args().nth(1).as_deref() == Some("--update") => {
            Ok(kept_setup::install::update(&mut package, &places)?)
        }
        Some(package) => wizard::run(places, package),
        None => uninstall::run(places),
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("Kept is for Windows only.");
}
