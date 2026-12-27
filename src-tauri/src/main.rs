// Native test drivers exchange verification results over inherited pipes on Windows.
#![cfg_attr(
    all(
        not(debug_assertions),
        not(any(
            feature = "preview-probe",
            feature = "chat-probe",
            feature = "lifecycle-probe"
        ))
    ),
    windows_subsystem = "windows"
)]

#[cfg(feature = "chat-probe")]
#[path = "../../tests/chat-probe/native.rs"]
mod chat_probe;

#[cfg(feature = "preview-probe")]
mod preview_probe;

#[cfg(not(any(feature = "chat-probe", feature = "preview-probe")))]
mod workspace;

/// Start the desktop event loop with one data owner; isolated probes never initialize user storage.
fn main() {
    #[cfg(all(
        target_os = "macos",
        not(any(
            feature = "chat-probe",
            feature = "preview-probe",
            feature = "lifecycle-probe"
        ))
    ))]
    workspace::system_language::apply();
    let builder = tauri::Builder::default();
    #[cfg(not(any(feature = "chat-probe", feature = "preview-probe")))]
    let commands: Box<tauri::ipc::InvokeHandler<tauri::Wry>> = Box::new(tauri::generate_handler![
        workspace::preview::preview_action,
        workspace::choose_workspace,
        workspace::onboarding::workspace_defaults,
        workspace::providers::select_image_model,
        workspace::credential_vault,
        workspace::credentials::credential_list,
        workspace::credentials::credential_save,
        workspace::credentials::credential_switch,
        workspace::credentials::credential_remove,
        workspace::credentials::credential_clear,
        workspace::credentials::credential_restore,
        workspace::credentials::credential_pending,
        workspace::credentials::credential_resolve,
        workspace::credentials::watch_credentials,
        workspace::cloud::cloud_settings,
        workspace::images::image_config,
        workspace::images::image_configure,
        workspace::images::image_tasks,
        workspace::images::image_open,
        workspace::images::image_generate,
        workspace::onboarding::runtime_versions,
        workspace::onboarding::test_chromium_window,
        workspace::onboarding::check_environment_updates,
        workspace::onboarding::update_environment,
        workspace::onboarding::inspect_environment,
        workspace::onboarding::download_setup,
        workspace::onboarding::finish_setup,
        workspace::onboarding::cancel_setup_download,
        workspace::project_action,
        workspace::resolve_close,
        workspace::list_projects,
        workspace::remember_workspace,
        workspace::browser::browser_action,
        workspace::browser::browser_choose_files,
        workspace::browser::browser_show_download,
        workspace::browser::watch_browser,
        workspace::office_action,
        workspace::watch_office,
        workspace::runtime_states,
        workspace::notifications::watch_system,
        workspace::notifications::diagnostics,
        workspace::releases::check_update,
        workspace::releases::open_releases,
        workspace::releases::backup_config,
        workspace::releases::preview_restore,
        workspace::releases::restore_config,
        workspace::files::list_files,
        workspace::files::read_file,
        workspace::files::media_version,
        workspace::files::reveal_file,
        workspace::files::ignore_private,
        workspace::files::dropped_files,
        workspace::files::file_changes,
        workspace::files::file_change,
        workspace::files::undo_change,
        workspace::mcp_services::mcp_service_list,
        workspace::mcp_services::mcp_service_scan,
        workspace::mcp_services::mcp_service_import,
        workspace::mcp_services::mcp_service_detail,
        workspace::mcp_services::mcp_service_content,
        workspace::mcp_services::mcp_service_save,
        workspace::mcp_services::mcp_service_retest,
        workspace::mcp_services::mcp_service_switch,
        workspace::mcp_services::mcp_service_remove,
        workspace::mcp_services::mcp_service_clear_logs,
        workspace::mcp_services::mcp_service_reset,
        workspace::mcp_services::mcp_service_cancel,
        workspace::mcp_services::mcp_service_status,
        workspace::mcp_services::mcp_service_close,
        workspace::mcp_services::mcp_call_check,
        workspace::mcp_services::mcp_service_place,
        workspace::mcp_services::mcp_service_copy,
        workspace::execution::preview_attachment,
        workspace::execution::list_conversations,
        workspace::execution::list_external_chats,
        workspace::execution::cancel_external_scan,
        workspace::execution::preview_external_chat,
        workspace::execution::rename_conversation,
        workspace::execution::list_task_history,
        workspace::execution::read_task_detail,
        workspace::execution::cancel_task_history,
        workspace::execution::change_conversation,
        workspace::execution::reset_context,
        workspace::execution::export_history,
        workspace::execution::submit_execution,
        workspace::execution::lookup_submission,
        workspace::execution::change_queue,
        workspace::execution::watch_execution,
        workspace::execution::stop_execution,
        workspace::execution::answer_execution,
        workspace::retry_runtime,
        workspace::restart_runtime,
        workspace::load_area,
        workspace::tool_detail,
        workspace::load_preferences,
        workspace::save_preferences,
        workspace::list_providers,
        workspace::providers::add_provider,
        workspace::providers::edit_provider,
        workspace::providers::change_catalog,
        workspace::providers::preview_context,
        workspace::providers::preview_selection,
        workspace::providers::set_default_context,
        workspace::providers::select_models,
        workspace::providers::select_area_policy,
        workspace::providers::fetch_provider_models,
        workspace::providers::test_provider,
        workspace::providers::cancel_provider_test,
    ]);
    #[cfg(not(any(feature = "chat-probe", feature = "preview-probe")))]
    let builder = workspace::files::configure(workspace::preview::configure(builder))
        .setup(workspace::setup)
        .invoke_handler(move |call| {
            // Reject all application commands from every child before decoding even one argument.
            if call.message.webview().label() != "main" {
                call.resolver.reject("untrusted view");
                return true;
            }
            commands(call)
        });
    #[cfg(feature = "chat-probe")]
    let builder = chat_probe::configure(builder);
    #[cfg(feature = "preview-probe")]
    let builder = preview_probe::configure(builder);
    let app = builder
        .build(tauri::generate_context!())
        .expect("could not start the ZoneCode desktop application");
    app.run(|_handle, _event| {
        #[cfg(not(any(feature = "chat-probe", feature = "preview-probe")))]
        workspace::handle_event(_handle, _event);
    });
}
