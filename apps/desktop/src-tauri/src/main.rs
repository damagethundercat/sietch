#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
fn main() {
    // Before Tauri starts threads: this updates the process PATH.
    sietch_core::settings::hydrate_login_shell_path();
    sietch_desktop::run()
}
