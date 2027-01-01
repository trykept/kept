#![windows_subsystem = "windows"]

#[cfg(windows)]
fn main() -> std::process::ExitCode {
    use kept_platform::paths::Paths;
    use kept_recorder::{app::App, window};
    use std::process::ExitCode;
    use windows::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};
    use windows::Win32::UI::HiDpi::*;

    let fail = |message: &str| {
        // Shows the message when started from a terminal.
        let _ = unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
        eprintln!("{message}");
        ExitCode::FAILURE
    };
    let Some(paths) = Paths::find() else { return fail("Windows did not say where settings are kept.") };
    let args: Vec<_> = std::env::args().skip(1).collect();
    let args: Vec<_> = args.iter().map(String::as_str).collect();
    let seconds = match args[..] {
        [] if window::tell_started_again(&paths.window_class) => return ExitCode::SUCCESS,
        [] => {
            let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
            if let Some(dir) = paths.log.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            if let Ok(f) = std::fs::File::create(&paths.log) {
                tracing_subscriber::fmt().with_writer(std::sync::Mutex::new(f)).with_ansi(false).init();
            }
            return match App::new(paths) {
                Ok(app) => {
                    app.run();
                    ExitCode::SUCCESS
                }
                Err(e) => fail(&format!("Kept could not start: {e}")),
            };
        }
        ["save"] => None,
        ["save", n] if n.parse::<u32>().is_ok_and(|n| n > 0) => n.parse().ok(),
        _ => return fail("Use: kept, or kept save [seconds]"),
    };
    if window::ask_to_save(&paths.window_class, seconds) {
        ExitCode::SUCCESS
    } else {
        fail("Kept is not running.")
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("This system is not supported yet.");
}
