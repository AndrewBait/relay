//! Local-only receiver. One row represents the durable business effect.
use crate::{App, signature};
use axum::{
    Router,
    body::Bytes,
    extract::{DefaultBodyLimit, State},
    http::{HeaderMap, StatusCode as S},
    routing::{get, post},
};
use uuid::Uuid;
pub fn router(app: App) -> Router {
    Router::new()
        .route("/webhook", post(receive))
        .route("/health/ready", get(ready))
        .layer(DefaultBodyLimit::max(256 * 1024))
        .with_state(app)
}
async fn ready(State(app): State<App>) -> S {
    match sqlx::query_scalar::<_, String>(
        "SELECT mode FROM receiver_modes WHERE tenant='sandbox-1'",
    )
    .fetch_one(&app.pool)
    .await
    {
        Ok(mode) if mode != "down" => S::OK,
        _ => S::SERVICE_UNAVAILABLE,
    }
}
async fn receive(State(app): State<App>, h: HeaderMap, body: Bytes) -> Result<S, S> {
    let header = |name: &str| {
        h.get(name)
            .and_then(|v| v.to_str().ok())
            .ok_or(S::UNAUTHORIZED)
    };
    let endpoint: Uuid = header("x-endpoint-id")?
        .parse()
        .map_err(|_| S::UNAUTHORIZED)?;
    let event = header("x-event-id")?;
    let ts = header("x-timestamp")?
        .parse()
        .map_err(|_| S::UNAUTHORIZED)?;
    let (tenant, version): (String, i32) =
        sqlx::query_as("SELECT tenant,key_version FROM endpoints WHERE id=$1")
            .bind(endpoint)
            .fetch_one(&app.pool)
            .await
            .map_err(|_| S::UNAUTHORIZED)?;
    let key = app
        .secret(&tenant, endpoint, version)
        .ok_or(S::UNAUTHORIZED)?;
    if !signature::verify(
        &key,
        time::OffsetDateTime::now_utc().unix_timestamp(),
        ts,
        event,
        &body,
        header("x-signature")?,
    ) {
        return Err(S::UNAUTHORIZED);
    }
    let payload: serde_json::Value = serde_json::from_slice(&body).map_err(|_| S::BAD_REQUEST)?;
    if payload["event_id"].as_str() != Some(event) {
        return Err(S::BAD_REQUEST);
    }
    let mut tx = app.pool.begin().await.map_err(|_| S::SERVICE_UNAVAILABLE)?;
    let mode: String = sqlx::query_scalar("SELECT mode FROM receiver_modes WHERE tenant=$1")
        .bind(&tenant)
        .fetch_one(&mut *tx)
        .await
        .map_err(|_| S::SERVICE_UNAVAILABLE)?;
    if mode == "down" {
        return Err(S::SERVICE_UNAVAILABLE);
    }
    let (calls, received): (i32, bool) = sqlx::query_as(
        "INSERT INTO receiver_state(tenant,event_id) VALUES($1,$2) ON CONFLICT(tenant,event_id) DO
         UPDATE SET calls=receiver_state.calls+1 RETURNING calls,received_at IS NOT NULL",
    )
    .bind(&tenant)
    .bind(event)
    .fetch_one(&mut *tx)
    .await
    .map_err(|_| S::SERVICE_UNAVAILABLE)?;
    let success = received || mode == "healthy" || calls > 2;
    if success && !received {
        sqlx::query("UPDATE receiver_state SET received_at=now() WHERE tenant=$1 AND event_id=$2")
            .bind(&tenant)
            .bind(event)
            .execute(&mut *tx)
            .await
            .map_err(|_| S::SERVICE_UNAVAILABLE)?;
    }
    tx.commit().await.map_err(|_| S::SERVICE_UNAVAILABLE)?;
    if success {
        Ok(S::NO_CONTENT)
    } else {
        Err(S::SERVICE_UNAVAILABLE)
    }
}
