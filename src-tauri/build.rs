fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Only commands named here and in `capabilities` can be called by the page.
    let manifest = tauri_build::AppManifest::new().commands(&[
        "start",
        "review",
        "folders",
        "made_by",
        "find",
        "scan",
        "stop",
        "show",
        "save_settings",
        "check",
        "clear",
        "stop_clearing",
        "leftovers",
        "settle",
        "choose_drive",
        "start_with_windows",
        "project_page",
    ]);
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(manifest))?;
    Ok(())
}
