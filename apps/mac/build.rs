fn main() {
    // The first window's commands, and no others: with a manifest, a command
    // runs only for a window whose capability names it (capabilities/).
    let commands = tauri_build::AppManifest::new().commands(&["first_window", "pick_folder", "start"]);
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(commands)).expect("tauri-build");
}
