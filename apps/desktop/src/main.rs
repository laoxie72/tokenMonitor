#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod data;
mod route;
mod ui;

fn main() {
    let args: Vec<_> = std::env::args().collect();
    let smoke = args.iter().any(|a| a == "--self-test");
    let preview = smoke || args.iter().any(|a| a == "--preview");
    ui::run(preview, smoke);
}
