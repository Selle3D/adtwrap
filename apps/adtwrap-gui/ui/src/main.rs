//! The adtwrap window's front end. Built by Trunk to WebAssembly and loaded by Tauri; all
//! file and process work happens in the backend commands.

mod api;
mod config_table;
mod delivery;
mod docfile;
mod dto;
mod editor;
mod files;
mod linediff;
mod md;
mod menu;
mod modals;
mod script;
mod settings;
mod shell;
mod start;
mod state;
mod steps;
mod templates;
mod widgets;

fn main() {
    console_error_panic_hook::set_once();
    leptos::mount::mount_to_body(shell::App);
}
