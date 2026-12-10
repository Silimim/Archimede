fn main() {
    // I comandi dell'app sono dichiarati nel manifest: così ognuno ha un permesso
    // `allow-<comando>` e la UI può invocare solo quelli concessi nelle capability.
    let manifest = tauri_build::AppManifest::new().commands(&["app_info"]);
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(manifest))
        .expect("errore nella build di Tauri");
}
