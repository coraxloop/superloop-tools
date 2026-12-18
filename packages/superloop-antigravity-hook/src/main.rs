fn main() -> std::process::ExitCode {
    superloop_machine_output::version_or_exit(
        "superloop-antigravity-hook",
        env!("CARGO_PKG_VERSION"),
        None,
    );
    std::panic::set_hook(Box::new(|_| {}));
    std::process::ExitCode::from(superloop_antigravity_hook::execute(
        &std::env::args_os().skip(1).collect::<Vec<_>>(),
    ))
}
