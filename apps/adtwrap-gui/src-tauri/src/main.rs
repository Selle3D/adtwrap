//! The adtwrap window: a thin Tauri layer over `adtwrap-app`. The front end can only call
//! the commands registered here; every path it sends is checked against the registered
//! company folders before anything is read or written.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[allow(unsafe_code)]
mod ask;
mod commands;
mod lsp;

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use tauri::{Emitter, Manager};

/// Set once the window was asked to close and the front end is saving.
static CLOSING: AtomicBool = AtomicBool::new(false);
/// Counts close requests, so the fallback of one the front end answered with
/// [`close_wait`] does not close the window.
static CLOSE_REQUEST: AtomicU64 = AtomicU64::new(0);

/// The front end asks the packager before closing (a build or test still runs): the
/// window stays until it calls `quit`, and the next close request is asked about again.
#[tauri::command]
fn close_wait() {
    CLOSE_REQUEST.fetch_add(1, Ordering::SeqCst);
    CLOSING.store(false, Ordering::SeqCst);
}

/// Whether the window may load `url`: only the app itself. A link that would take the
/// window elsewhere is refused; links from the editors go to the default browser through
/// `open_link` instead. (A request for a new window is refused already: the window sets no
/// handler for it.)
fn stays_in_app(url: &tauri::Url) -> bool {
    match url.scheme() {
        "tauri" | "about" | "data" | "blob" => true,
        "http" | "https" => {
            url.host_str() == Some("tauri.localhost")
                || (cfg!(debug_assertions)
                    && url.host_str() == Some("127.0.0.1")
                    && url.port() == Some(1420))
        }
        _ => false,
    }
}

fn main() {
    adtwrap_process::system32_only();
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(
            tauri::plugin::Builder::<tauri::Wry>::new("navigation-guard")
                .on_navigation(|_, url| stays_in_app(url))
                .build(),
        )
        .manage(commands::State::load())
        .manage(lsp::Lsp::default())
        .setup(|app| {
            commands::keep_lock(app.handle().clone());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::app_info,
            commands::settings_update,
            commands::company_create,
            commands::companies_discover,
            commands::companies_pending,
            commands::companies_join,
            commands::company_remove,
            commands::company_use,
            commands::company_get,
            commands::company_save,
            commands::company_ignore_get,
            commands::company_ignore_set,
            commands::template_get,
            commands::template_save,
            commands::template_create,
            commands::template_rename,
            commands::template_delete,
            commands::template_move_defaults,
            commands::template_pick_image,
            commands::template_script_get,
            commands::template_script_save,
            commands::extensions_get,
            commands::extensions_save,
            commands::config_keys,
            commands::recent_open,
            commands::recent_note,
            commands::index,
            commands::package,
            commands::read_doc,
            commands::open_project,
            commands::close_project,
            commands::quit,
            commands::save_project,
            commands::preview,
            commands::build,
            commands::sign_in_needed,
            commands::pick_file,
            commands::pick_folder,
            commands::inspect,
            commands::new_package,
            commands::new_version,
            commands::import_installer,
            commands::set_icon,
            commands::notes_save,
            commands::catalog,
            commands::framework_options,
            commands::framework_args,
            commands::sandbox_tool,
            commands::framework_tools,
            commands::complete,
            commands::show_in_explorer,
            commands::open_default,
            commands::acquire_toolkit,
            commands::test_info,
            commands::run_test,
            commands::rejudge_tests,
            commands::apply_test_findings,
            commands::approval_state,
            commands::approve,
            commands::reviewer_certificate,
            commands::reviewer_add,
            commands::reviewer_remove,
            commands::cleanup_suggestions,
            commands::upgrade_preview,
            commands::import_variant,
            commands::add_prerequisite,
            commands::stop_sandboxes,
            commands::ignore_for_company,
            commands::session_status,
            commands::session_start,
            commands::session_step,
            commands::session_update,
            commands::session_connect,
            commands::session_end,
            commands::pfx_password,
            commands::publish_info,
            commands::built_files,
            commands::publish_sccm,
            commands::ws1_upload,
            commands::intune_upload,
            commands::sccm_folders,
            commands::sccm_applications,
            commands::sccm_dp_groups,
            commands::sccm_collections,
            commands::sccm_ad_groups,
            commands::sccm_status,
            commands::winget_search,
            commands::winget_versions,
            commands::winget_download,
            commands::intune_status,
            commands::intune_sign_in,
            commands::intune_sign_out,
            commands::intune_cancel,
            commands::intune_company_status,
            commands::intune_company_sign_in,
            commands::intune_company_sign_out,
            commands::cancel_run,
            commands::open_link,
            commands::publish_intune,
            commands::open_intune_app,
            commands::snippets,
            commands::reg_to_powershell,
            commands::per_user_detection,
            commands::package_folder_files,
            commands::open_package_folder,
            lsp::lsp_start,
            lsp::lsp_send,
            close_wait,
        ])
        .on_window_event(|window, event| match event {
            tauri::WindowEvent::DragDrop(tauri::DragDropEvent::Drop { paths, .. }) => {
                let paths: Vec<String> = paths.iter().map(|p| p.display().to_string()).collect();
                // The packager chose these: the commands that read a file may read them.
                window.state::<commands::State>().hand(paths.clone());
                let _ = window.emit("file-dropped", paths);
            }
            // The front end saves pending edits and NOTES.md, then calls `quit`. Should it
            // not answer, the window closes anyway after a while or on a second request;
            // unless it said it is asking the packager first (`close_wait`).
            tauri::WindowEvent::CloseRequested { api, .. } => {
                if !CLOSING.swap(true, Ordering::SeqCst) {
                    api.prevent_close();
                    let request = CLOSE_REQUEST.fetch_add(1, Ordering::SeqCst) + 1;
                    let _ = window.emit("close-requested", ());
                    let window = window.clone();
                    std::thread::spawn(move || {
                        std::thread::sleep(Duration::from_secs(10));
                        if CLOSE_REQUEST.load(Ordering::SeqCst) == request {
                            let _ = window.destroy();
                        }
                    });
                }
            }
            tauri::WindowEvent::Destroyed => {
                window.state::<commands::State>().release();
                window.state::<lsp::Lsp>().stop();
            }
            _ => {}
        })
        .run(tauri::generate_context!())
        .expect("the adtwrap window failed to start");
}
