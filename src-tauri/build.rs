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
        "close_dialog",
        "leftovers",
        "settle",
        "choose_drive",
        "start_with_windows",
        "project_page",
        "look_for_update",
        "install_update",
        "cancel_update",
        "put_off_update",
    ]);
    // Windows looks for its own libraries only in its own folder, so a file with such a
    // name beside DiskPier is not loaded.
    println!("cargo:rustc-link-arg-bins=/DEPENDENTLOADFLAG:0x800");
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(manifest))?;
    Ok(())
}
