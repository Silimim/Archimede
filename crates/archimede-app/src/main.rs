// Nelle build di release niente finestra console su Windows.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    archimede_app::run();
}
