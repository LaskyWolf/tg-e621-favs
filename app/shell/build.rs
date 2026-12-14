fn main() {
    // `page_state` is called by the Fur Affinity and X windows; only the capability in capabilities/ lets them.
    tauri_build::try_build(
        tauri_build::Attributes::new()
            .app_manifest(tauri_build::AppManifest::new().commands(&["page_state"])),
    )
    .expect("tauri build failed");
}
