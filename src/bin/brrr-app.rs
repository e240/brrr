// Separate desktop launcher; no console window on Windows.
#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

fn main() {
    if let Err(error) = carma::desktop::run() {
        eprintln!("BRRR could not start: {}", error);
        std::process::exit(1);
    }
}
