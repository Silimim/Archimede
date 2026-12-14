fn main() {
    // I comandi dell'app sono dichiarati nel manifest: così ognuno ha un permesso
    // `allow-<comando>` e la UI può invocare solo quelli concessi nelle capability.
    let manifest = tauri_build::AppManifest::new().commands(&[
        "app_info",
        "list_roots",
        "pick_root_folder",
        "add_root",
        "update_root",
        "remove_root",
        "get_tree",
        "rescan",
        "apply_override",
        "list_overrides",
        "remove_override",
        "open_on_github",
        "open_in_file_manager",
        "detect_tools",
        "set_window_effect",
        "plan_job",
        "start_job",
        "cancel_job",
        "list_jobs",
        "get_job",
        "subscribe_job_log",
        "unsubscribe_job_log",
        "read_step_log",
        "get_error_report",
        "archive_errors",
        "list_branches",
        "open_job_folder",
        "docker_status",
        "get_docker_config",
        "set_docker_config",
        "ai_health",
        "list_ai_sessions",
        "get_ai_session",
        "get_ai_diff",
        "accept_ai_fix",
    ]);
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(manifest))
        .expect("errore nella build di Tauri");
}
