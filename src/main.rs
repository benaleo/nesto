use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use nesto::config::Config;
use nesto::serve::{ServeOptions, serve};
use nesto::storage::S3Store;
use nesto::{AppState, app, panic_hook, subscriber};

fn main() -> ExitCode {
    let rust_log = std::env::var("RUST_LOG").unwrap_or_default();
    if tracing::subscriber::set_global_default(subscriber(&rust_log, std::io::stdout)).is_err() {
        return fail("cannot set up logging");
    }
    std::panic::set_hook(Box::new(panic_hook));
    let config = match Config::from_lookup(|name| std::env::var_os(name)) {
        Ok(config) => config,
        Err(e) => return fail(&e.to_string()),
    };
    let Ok(runtime) = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    else {
        return fail("cannot start the runtime");
    };
    let code = runtime.block_on(run(config));
    // a running conversion must not block the exit
    runtime.shutdown_timeout(Duration::from_secs(1));
    code
}

async fn run(config: Config) -> ExitCode {
    let Ok(shutdown) = shutdown_signal() else {
        return fail("cannot listen for signals");
    };
    let Ok(listener) = tokio::net::TcpListener::bind(("0.0.0.0", config.port)).await else {
        return fail("cannot bind the port");
    };
    let state = AppState::new(
        config.key_hash,
        config.max_upload_bytes,
        Arc::new(S3Store::new()),
    );
    tracing::info!(port = config.port, "listening");
    serve(listener, app(state), ServeOptions::default(), shutdown).await;
    ExitCode::SUCCESS
}

#[cfg(unix)]
fn shutdown_signal() -> std::io::Result<impl Future<Output = ()>> {
    use tokio::signal::unix::{SignalKind, signal};
    let mut terminate = signal(SignalKind::terminate())?;
    Ok(async move {
        tokio::select! {
            _ = terminate.recv() => {}
            _ = tokio::signal::ctrl_c() => {}
        }
    })
}

#[cfg(not(unix))]
fn shutdown_signal() -> std::io::Result<impl Future<Output = ()>> {
    Ok(async {
        let _ = tokio::signal::ctrl_c().await;
    })
}

fn fail(message: &str) -> ExitCode {
    eprintln!("nesto: {message}");
    ExitCode::FAILURE
}
