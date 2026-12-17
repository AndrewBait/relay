mod api;
pub mod receiver;
mod signature;
pub mod worker;
pub use api::api;

use axum::{
    Json,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde_json::json;
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use std::{sync::Arc, time::Duration};
use subtle::ConstantTimeEq;
use tokio::sync::broadcast;
use uuid::Uuid;

#[derive(Clone)]
pub struct App {
    pool: PgPool,
    keys: Arc<Vec<(String, [u8; 32])>>,
    url: String,
    http: reqwest::Client,
    changes: broadcast::Sender<String>,
}
impl App {
    pub async fn new(
        pool: PgPool,
        primary: String,
        secondary: Option<String>,
        port: u16,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let url = format!("http://127.0.0.1:{port}/webhook");
        if secondary.as_ref() == Some(&primary) {
            return Err("tenant credentials must differ".into());
        }
        let mut keys = Vec::new();
        for (i, key) in std::iter::once(primary).chain(secondary).enumerate() {
            if key.len() < 16 || !key.bytes().all(|b| b.is_ascii_graphic()) {
                return Err("API keys need at least 16 visible ASCII characters".into());
            }
            keys.push((
                format!("sandbox-{}", i + 1),
                Sha256::digest(key.as_bytes()).into(),
            ));
        }
        // Enable migration support only on the active PostgreSQL driver.
        use sqlx::SqlSafeStr;
        use sqlx_core::migrate::{Migration, MigrationType, Migrator};
        let init = Migration::new(
            1,
            "relay".into(),
            MigrationType::Simple,
            include_str!("../migrations/0001_relay.sql").into_sql_str(),
            false,
        );
        Migrator::with_migrations(vec![init]).run(&pool).await?;
        for (i, (tenant, _)) in keys.iter().enumerate() {
            sqlx::query("INSERT INTO endpoints(id,tenant,name,url) VALUES ($1,$2,'Local receiver',$3) ON CONFLICT
         (id) DO UPDATE SET url=excluded.url")
    .bind(Uuid::from_u128((i+1) as u128)).bind(tenant).bind(&url).execute(&pool).await?;
            sqlx::query("INSERT INTO receiver_modes(tenant) VALUES ($1) ON CONFLICT DO NOTHING")
                .bind(tenant)
                .execute(&pool)
                .await?;
        }
        Ok(Self {
            pool,
            keys: Arc::new(keys),
            url,
            http: reqwest::Client::builder()
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(Duration::from_secs(3))
                .build()?,
            changes: broadcast::channel(128).0,
        })
    }
    fn tenant(&self, token: &str) -> Option<String> {
        let digest: [u8; 32] = Sha256::digest(token.as_bytes()).into();
        self.keys
            .iter()
            .find(|(_, key)| bool::from(key.ct_eq(&digest)))
            .map(|(s, _)| s.clone())
    }
    fn secret(&self, tenant: &str, id: Uuid, version: i32) -> Option<String> {
        self.keys
            .iter()
            .find(|(t, _)| t == tenant)
            .map(|(_, key)| signature::derive(key, id, version))
    }
    fn refresh(&self, tenant: &str) {
        let _ = self.changes.send(tenant.to_owned());
    }
}
struct Fail(StatusCode, &'static str);
type ResultApi<T> = Result<T, Fail>;
impl IntoResponse for Fail {
    fn into_response(self) -> Response {
        (self.0, Json(json!({"error":self.1}))).into_response()
    }
}
impl From<sqlx::Error> for Fail {
    fn from(e: sqlx::Error) -> Self {
        if matches!(e, sqlx::Error::RowNotFound) {
            return Fail(StatusCode::NOT_FOUND, "not_found");
        }
        tracing::error!(code=?e.as_database_error().and_then(|d|d.code()),"database operation failed");
        Fail(StatusCode::SERVICE_UNAVAILABLE, "database_unavailable")
    }
}
