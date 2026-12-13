use ai_trade_plan::{app, config::Secrets, config::Settings};
use tracing_subscriber::{fmt, EnvFilter};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    fmt()
        .json()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| "info,ai_trade_plan=info".into()))
        .init();

    let settings = Settings::load()?;
    let secrets = Secrets::from_env();
    let bind = settings.server.bind.clone();

    let router = app::build(settings, secrets).await?;

    let listener = tokio::net::TcpListener::bind(&bind).await?;
    tracing::info!(%bind, "ai-trade-plan listening");
    axum::serve(listener, router)
        .with_graceful_shutdown(shutdown_signal())
        .await?;
    Ok(())
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut s) = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            s.recv().await;
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();
    tokio::select! { _ = ctrl_c => {}, _ = terminate => {} }
    tracing::info!("shutting down");
}
