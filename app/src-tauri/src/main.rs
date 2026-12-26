// Без этого Windows открыла бы рядом с окном консоль.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use linefront_app::desk::{Desk, Request};
use tauri::ipc::Response;
use tauri::{Manager, State};

#[tauri::command(async)]
fn ask(desk: State<'_, Desk>, request: Request) -> Result<Response, String> {
    let answer = desk.answer(request);
    answer.map(Response::new).map_err(|error| error.to_string())
}

/// Открывает папку с мирами в проводнике.
#[tauri::command(async)]
fn show_folder(desk: State<'_, Desk>) -> Result<(), String> {
    let program = if cfg!(windows) {
        "explorer"
    } else {
        "xdg-open"
    };
    let folder = desk.folder().map_err(|error| error.to_string())?;
    std::process::Command::new(program)
        .arg(folder)
        .spawn()
        .map(drop)
        .map_err(|error| format!("не удалось открыть папку «{}»: {error}", folder.display()))
}

#[expect(
    clippy::disallowed_types,
    reason = "HashMap создаёт сам Tauri, порядок в нём ни на что не влияет"
)]
fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let folder = app.path().app_local_data_dir()?.join("worlds");
            app.manage(Desk::new(folder));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![ask, show_folder])
        .run(tauri::generate_context!())
        .expect("окно не удалось создать");
}
