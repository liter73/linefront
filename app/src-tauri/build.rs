use std::fmt::Write;
use std::path::PathBuf;

/// Сценарии, с которых можно начать новый мир.
const SCENARIOS: [&str; 2] = ["ukraine-2022", "two-banks"];

fn main() {
    embed_scenarios();
    tauri_build::build();
}

/// Кладёт файлы сценариев внутрь программы, чтобы она работала одним файлом.
fn embed_scenarios() {
    let folder = |name: &str| PathBuf::from(std::env::var_os(name).expect("cargo задаёт папку"));
    let root = folder("CARGO_MANIFEST_DIR").join("../../data/scenarios");
    let mut list = String::from("&[\n");
    for key in SCENARIOS {
        let from = root.join(key).canonicalize().expect("папка сценария");
        println!("cargo::rerun-if-changed={}", from.display());
        let entries = std::fs::read_dir(&from).expect("папка сценария");
        let mut paths: Vec<PathBuf> = entries.map(|entry| entry.expect("файл").path()).collect();
        paths.sort();
        let _ = writeln!(list, "({key:?}, &[");
        for path in paths {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            if !name.ends_with(".md") {
                let _ = writeln!(list, "({name:?}, include_bytes!({path:?})),");
            }
        }
        list.push_str("]),\n");
    }
    list.push(']');
    std::fs::write(folder("OUT_DIR").join("scenarios.rs"), list).expect("список сценариев");
}
