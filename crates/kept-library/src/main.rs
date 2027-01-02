#![windows_subsystem = "windows"]

#[cfg(windows)]
mod app;
#[cfg(windows)]
mod config;
#[cfg(windows)]
mod editor;
#[cfg(windows)]
mod links;
#[cfg(windows)]
mod share;
#[cfg(windows)]
mod thumbs;

slint::include_modules!();

#[cfg(windows)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let paths = kept_platform::paths::Paths::find().ok_or("Windows did not say where clips are kept")?;
    // A second start shows the window that is already open. Tests use their own folder and window.
    let own = std::env::var_os("KEPT_DATA").is_some();
    if !own && kept_platform::shell::bring_forward("Window Class", "Kept") {
        return Ok(());
    }
    let window = Main::new()?;
    app::start(&window, paths);
    // The window exists only once it runs.
    let corners = std::rc::Rc::new(slint::Timer::default());
    let again = corners.clone();
    corners.start(slint::TimerMode::Repeated, std::time::Duration::from_millis(15), move || {
        if kept_platform::shell::round_corners() {
            again.stop();
        }
    });
    window.run()?;
    app::end();
    Ok(())
}

#[cfg(not(windows))]
fn main() {
    eprintln!("Kept is for Windows only.");
}
