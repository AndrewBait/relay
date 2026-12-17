use relay::{App, api, receiver, worker};
use sqlx::postgres::PgPoolOptions;
use std::{env, error::Error};
use tokio::{net::TcpListener, signal};
use tokio_util::sync::CancellationToken;

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    tracing_subscriber::fmt()
        .with_max_level(tracing::Level::INFO)
        .init();
    let pool = PgPoolOptions::new()
        .max_connections(8)
        .connect(&env::var("DATABASE_URL")?)
        .await?;
    let api_addr = env::var("RELAY_PORT")
        .unwrap_or_else(|_| "8101".into())
        .parse::<u16>()?;
    let receiver_addr = env::var("RECEIVER_PORT")
        .unwrap_or_else(|_| "8201".into())
        .parse::<u16>()?;
    let api_listener = TcpListener::bind(("127.0.0.1", api_addr)).await?;
    let demo_listener = TcpListener::bind(("127.0.0.1", receiver_addr)).await?;
    let app = App::new(
        pool,
        env::var("API_KEY")?,
        env::var("RELAY_SECONDARY_KEY").ok(),
        receiver_addr,
    )
    .await?;
    let stop = CancellationToken::new();
    let shutdown = stop.clone();
    tokio::spawn(async move {
        #[cfg(unix)]
        {
            let mut term = signal::unix::signal(signal::unix::SignalKind::terminate())
                .expect("install SIGTERM handler");
            tokio::select! { _=signal::ctrl_c()=>{}, _=term.recv()=>{}}
        }
        #[cfg(not(unix))]
        let _ = signal::ctrl_c().await;
        shutdown.cancel();
    });
    let jobs = tokio::spawn(worker::run(app.clone(), stop.clone()));
    tracing::info!(api_addr, receiver_addr, "Relay ready on loopback");
    tokio::try_join!(
        axum::serve(api_listener, api(app.clone()))
            .with_graceful_shutdown(stop.clone().cancelled_owned()),
        axum::serve(demo_listener, receiver::router(app))
            .with_graceful_shutdown(stop.cancelled_owned())
    )?;
    jobs.await?;
    Ok(())
}
