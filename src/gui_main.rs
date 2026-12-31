#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
mod appearance;
#[cfg(windows)]
mod artwork;
#[cfg(windows)]
mod composition;
#[allow(dead_code)]
mod core;
#[cfg(windows)]
mod desktop;
#[cfg(windows)]
mod settings;
#[cfg(windows)]
mod startup;

#[cfg(windows)]
fn main() {
    desktop::run();
}

#[cfg(not(windows))]
fn main() {
    eprintln!(
        "The native desktop interface requires Windows. Use project-splitter for the cross-platform CLI."
    );
}
