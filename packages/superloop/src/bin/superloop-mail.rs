use std::process::ExitCode;
fn main() -> ExitCode {
    superloop_machine_output::version_or_exit("superloop-mail", env!("CARGO_PKG_VERSION"), None);
    let arguments = std::env::args_os().skip(1).collect::<Vec<_>>();
    if arguments
        .first()
        .is_some_and(|mode| mode == "serve" || mode == "_serve" || mode == "scan")
    {
        // SAFETY: this service has not started threads before its entry.
        #[allow(unsafe_code)]
        unsafe {
            superloop_cli_common::host_priority::apply(
                None,
                superloop_cli_common::host_priority::ChainRole::Entry,
                &mut std::io::stderr().lock(),
            );
        }
        let _installed = superloop_machine_output::init_json_tracing(false, tracing::Level::INFO);
    }
    ExitCode::from(loop_home::mail::command::entry(
        &arguments,
        &mut std::io::stderr().lock(),
    ))
}
