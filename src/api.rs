use crate::{App, Fail, ResultApi};
use axum::{
    Extension, Json, Router,
    extract::{DefaultBodyLimit, Path, Request, State},
    http::{HeaderMap, StatusCode as S},
    middleware::{self, Next},
    response::{
        IntoResponse, Sse,
        sse::{Event, KeepAlive},
    },
    routing::{get, post},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use time::OffsetDateTime;
use tokio_stream::{StreamExt, wrappers::BroadcastStream};
use utoipa::{OpenApi, ToSchema};

use uuid::Uuid;

#[derive(OpenApi)]
#[openapi(paths(add_endpoint,endpoints,events,deliveries,detail,replay,set_demo,demo,stream,rotate),
 components(schemas(Target,Envelope,Payload,Mode,Delivery,Attempt,Ack)),modifiers(&Security),security(("bearer"=[])))]
struct Doc;
struct Security;
impl utoipa::Modify for Security {
    fn modify(&self, doc: &mut utoipa::openapi::OpenApi) {
        use utoipa::openapi::security::*;
        doc.components.as_mut().unwrap().add_security_scheme(
            "bearer",
            SecurityScheme::Http(Http::new(HttpAuthScheme::Bearer)),
        );
    }
}
async fn auth(
    State(app): State<App>,
    mut req: Request,
    next: Next,
) -> ResultApi<axum::response::Response> {
    let tenant = req
        .headers()
        .get("authorization")
        .and_then(|s| s.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer "))
        .and_then(|s| app.tenant(s))
        .ok_or(Fail(S::UNAUTHORIZED, "unauthorized"))?;
    req.extensions_mut().insert(tenant);
    let mut resp = next.run(req).await;
    resp.headers_mut()
        .insert("cache-control", "no-store".parse().unwrap());
    Ok(resp)
}
pub fn api(app: App) -> Router {
    Router::new()
        .route("/v1/endpoints", get(endpoints).post(add_endpoint))
        .route("/v1/endpoints/{id}/rotate", post(rotate))
        .route("/v1/events", post(events))
        .route("/v1/deliveries", get(deliveries))
        .route("/v1/deliveries/{id}", get(detail))
        .route("/v1/deliveries/{id}/replays", post(replay))
        .route("/v1/demo", get(demo).post(set_demo))
        .route("/v1/stream", get(stream))
        .route("/metrics", get(metrics))
        .route_layer(middleware::from_fn_with_state(app.clone(), auth))
        .route("/health/live", get(|| async { S::OK }))
        .route("/health/ready", get(ready))
        .route("/openapi.json", get(|| async { Json(Doc::openapi()) }))
        .route(
            "/docs",
            get(|| async {
                let docs = if std::env::var("RELAY_STANDALONE").as_deref() == Ok("1") {
                    "http://127.0.0.1:8331/relay/docs"
                } else {
                    "http://127.0.0.1:8310/relay/docs"
                };
                axum::response::Redirect::temporary(docs)
            }),
        )
        .layer(DefaultBodyLimit::max(64 * 1024))
        .layer(tower::limit::ConcurrencyLimitLayer::new(128))
        .with_state(app)
}
async fn ready(State(app): State<App>) -> S {
    if sqlx::query("SELECT 1").execute(&app.pool).await.is_ok() {
        S::OK
    } else {
        S::SERVICE_UNAVAILABLE
    }
}
#[derive(Deserialize, ToSchema)]
struct Target {
    name: String,
    url: String,
}
#[utoipa::path(post,path="/v1/endpoints",request_body=Target,responses((status=201,description="Endpoint with one-time signing secret")))]
async fn add_endpoint(
    State(app): State<App>,
    Extension(tenant): Extension<String>,
    Json(input): Json<Target>,
) -> ResultApi<impl IntoResponse> {
    if input.url != app.url || input.name.trim().is_empty() || input.name.len() > 100 {
        return Err(Fail(S::BAD_REQUEST, "invalid_endpoint"));
    }
    let id = Uuid::new_v4();
    sqlx::query("INSERT INTO endpoints(id,tenant,name,url) VALUES($1,$2,$3,$4)")
        .bind(id)
        .bind(&tenant)
        .bind(&input.name)
        .bind(&input.url)
        .execute(&app.pool)
        .await?;
    Ok((
        S::CREATED,
        Json(json!({"id":id,"name":input.name,"url":input.url,"secret":app.secret(&tenant,id,1)})),
    ))
}
#[utoipa::path(post,path="/v1/endpoints/{id}/rotate",responses((status=200,description="New signing secret")))]
async fn rotate(
    State(app): State<App>,
    Extension(tenant): Extension<String>,
    Path(id): Path<Uuid>,
) -> ResultApi<Json<Value>> {
    // Serialize rotations and claims on the same endpoint. Reject a rotation
    // while an old secret may still be used in an outstanding HTTP request.
    let mut tx = app.pool.begin().await?;
    sqlx::query("SELECT id FROM endpoints WHERE tenant=$1 AND id=$2 FOR UPDATE")
        .bind(&tenant)
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;
    let busy: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM deliveries JOIN events USING(tenant,event_id) WHERE
         endpoint_id=$1 AND status='in_flight')",
    )
    .bind(id)
    .fetch_one(&mut *tx)
    .await?;
    if busy {
        return Err(Fail(S::CONFLICT, "receiver_busy"));
    }
    let version=sqlx::query_scalar(
        "UPDATE endpoints SET key_version=key_version+1 WHERE tenant=$1 AND id=$2 RETURNING key_version")
        .bind(&tenant).bind(id).fetch_one(&mut *tx).await?;
    tx.commit().await?;
    Ok(Json(
        json!({"id":id,"secret":app.secret(&tenant,id,version)}),
    ))
}
#[utoipa::path(get,path="/v1/endpoints",responses((status=200,description="Allowed endpoints")))]
async fn endpoints(
    State(app): State<App>,
    Extension(tenant): Extension<String>,
) -> ResultApi<Json<Value>> {
    let list = sqlx::query_scalar::<_, Value>(
        "SELECT jsonb_build_object('id',id,'url',url,'name',name) FROM endpoints WHERE tenant=$1
         ORDER BY id",
    )
    .bind(tenant)
    .fetch_all(&app.pool)
    .await?;
    Ok(Json(json!(list)))
}
#[derive(Serialize, Deserialize, ToSchema)]
struct Payload {
    event_id: String,
    #[serde(rename = "type")]
    kind: String,
    #[serde(with = "time::serde::rfc3339")]
    occurred_at: OffsetDateTime,
    data: Value,
}
#[derive(Serialize, Deserialize, ToSchema)]
struct Envelope {
    endpoint_id: Uuid,
    event: Payload,
}
#[derive(Serialize, ToSchema)]
struct Ack {
    event_id: String,
    delivery_id: Uuid,
}
async fn quota(app: &App, tenant: &str) -> ResultApi<()> {
    let count: i32 = sqlx::query_scalar(
        "INSERT INTO quotas(tenant,bucket,count) VALUES($1,date_trunc('second',now()),1) ON
         CONFLICT (tenant) DO UPDATE SET bucket=excluded.bucket,count=CASE WHEN
         excluded.bucket=quotas.bucket THEN quotas.count+1 ELSE 1 END RETURNING count",
    )
    .bind(tenant)
    .fetch_one(&app.pool)
    .await?;
    if count > 100 {
        return Err(Fail(S::TOO_MANY_REQUESTS, "rate_limited"));
    }
    Ok(())
}
#[utoipa::path(post,path="/v1/events",request_body=Envelope,params(("Idempotency-Key"=String,Header)),responses((status=202,body=Ack),(status=409,description="Idempotency conflict"),(status=429,description="Quota exceeded")))]
async fn events(
    State(app): State<App>,
    Extension(tenant): Extension<String>,
    headers: HeaderMap,
    Json(input): Json<Envelope>,
) -> ResultApi<impl IntoResponse> {
    let key = headers
        .get("idempotency-key")
        .and_then(|s| s.to_str().ok())
        .filter(|s| !s.trim().is_empty() && s.len() <= 128)
        .ok_or(Fail(S::BAD_REQUEST, "invalid_idempotency_key"))?;
    let id = &input.event.event_id;
    if id.is_empty()
        || id.len() > 128
        || !id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
        || input.event.kind.trim().is_empty()
        || input.event.kind.len() > 128
    {
        return Err(Fail(S::BAD_REQUEST, "invalid_event"));
    }
    quota(&app, &tenant).await?;
    let digest = Sha256::digest(serde_json::to_vec(&input).unwrap()).to_vec();
    let mut tx = app.pool.begin().await?;
    sqlx::query("SELECT id FROM endpoints WHERE tenant=$1 AND id=$2")
        .bind(&tenant)
        .bind(input.endpoint_id)
        .fetch_one(&mut *tx)
        .await?;
    let new = Uuid::new_v4();
    let inserted = sqlx::query(
        "INSERT INTO
         events(tenant,event_id,event_type,endpoint_id,idempotency_key,digest,original_id,body)
         VALUES($1,$2,$3,$4,$5,$6,$7,$8) ON CONFLICT DO NOTHING",
    )
    .bind(&tenant)
    .bind(id)
    .bind(&input.event.kind)
    .bind(input.endpoint_id)
    .bind(key)
    .bind(&digest)
    .bind(new)
    .bind(serde_json::to_vec(&input.event).unwrap())
    .execute(&mut *tx)
    .await?;
    let delivery_id = if inserted.rows_affected() == 1 {
        sqlx::query("INSERT INTO deliveries(id,tenant,event_id) VALUES($1,$2,$3)")
            .bind(new)
            .bind(&tenant)
            .bind(id)
            .execute(&mut *tx)
            .await?;
        new
    } else {
        sqlx::query_scalar(
            "SELECT original_id FROM events WHERE tenant=$1 AND idempotency_key=$2 AND digest=$3",
        )
        .bind(&tenant)
        .bind(key)
        .bind(digest)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(Fail(S::CONFLICT, "conflict"))?
    };
    tx.commit().await?;
    app.refresh(&tenant);
    Ok((
        S::ACCEPTED,
        Json(Ack {
            event_id: id.clone(),
            delivery_id,
        }),
    ))
}
#[derive(Serialize, ToSchema, sqlx::FromRow)]
struct Attempt {
    attempt_no: i32,
    response_code: Option<i32>,
    error: Option<String>,
    duration_ms: Option<i64>,
    #[serde(with = "time::serde::rfc3339")]
    created_at: OffsetDateTime,
}
#[derive(Serialize, ToSchema, sqlx::FromRow)]
struct Delivery {
    id: Uuid,
    event_id: String,
    event_type: String,
    endpoint_id: Uuid,
    status: String,
    attempt_count: i32,
    #[serde(with = "time::serde::rfc3339")]
    created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    next_attempt_at: Option<OffsetDateTime>,
    last_error: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    finished_at: Option<OffsetDateTime>,
    replay_of: Option<Uuid>,
    #[sqlx(skip)]
    #[serde(skip_serializing_if = "Option::is_none")]
    attempts: Option<Vec<Attempt>>,
}

#[utoipa::path(get,path="/v1/deliveries",responses((status=200,body=[Delivery])))]
async fn deliveries(
    State(app): State<App>,
    Extension(tenant): Extension<String>,
) -> ResultApi<Json<Vec<Delivery>>> {
    Ok(Json(
        sqlx::query_as(
            "SELECT d.*,e.event_type,e.endpoint_id FROM deliveries d JOIN events e
         USING(tenant,event_id) WHERE d.tenant=$1 ORDER BY d.created_at DESC LIMIT 200",
        )
        .bind(tenant)
        .fetch_all(&app.pool)
        .await?,
    ))
}
#[utoipa::path(get,path="/v1/deliveries/{id}",responses((status=200,body=Delivery)))]
async fn detail(
    State(app): State<App>,
    Extension(tenant): Extension<String>,
    Path(id): Path<Uuid>,
) -> ResultApi<Json<Delivery>> {
    let mut tx = app.pool.begin().await?;
    let mut item: Delivery = sqlx::query_as(
        "SELECT d.*,e.event_type,e.endpoint_id FROM deliveries d JOIN events e
         USING(tenant,event_id) WHERE d.tenant=$1 AND d.id=$2 FOR SHARE OF d",
    )
    .bind(tenant)
    .bind(id)
    .fetch_one(&mut *tx)
    .await?;
    item.attempts = Some(
        sqlx::query_as("SELECT * FROM attempts WHERE delivery_id=$1 ORDER BY attempt_no")
            .bind(id)
            .fetch_all(&mut *tx)
            .await?,
    );
    tx.commit().await?;
    Ok(Json(item))
}
#[utoipa::path(post,path="/v1/deliveries/{id}/replays",responses((status=202,body=Ack)))]
async fn replay(
    State(app): State<App>,
    Extension(tenant): Extension<String>,
    Path(id): Path<Uuid>,
) -> ResultApi<impl IntoResponse> {
    quota(&app, &tenant).await?;
    let delivery_id = Uuid::new_v4();
    let event_id = sqlx::query_scalar(
        "INSERT INTO deliveries(id,tenant,event_id,replay_of) SELECT $3,tenant,event_id,id FROM
         deliveries WHERE id=$1 AND tenant=$2 RETURNING event_id",
    )
    .bind(id)
    .bind(&tenant)
    .bind(delivery_id)
    .fetch_one(&app.pool)
    .await?;
    app.refresh(&tenant);
    Ok((
        S::ACCEPTED,
        Json(Ack {
            event_id,
            delivery_id,
        }),
    ))
}
#[derive(Deserialize, ToSchema)]
struct Mode {
    mode: String,
}
#[utoipa::path(post,path="/v1/demo",request_body=Mode,responses((status=200,description="Set flaky, healthy or down")))]
async fn set_demo(
    State(app): State<App>,
    Extension(tenant): Extension<String>,
    Json(mode): Json<Mode>,
) -> ResultApi<Json<Value>> {
    if !matches!(mode.mode.as_str(), "flaky" | "healthy" | "down") {
        return Err(Fail(S::BAD_REQUEST, "invalid_mode"));
    }
    sqlx::query("UPDATE receiver_modes SET mode=$1 WHERE tenant=$2")
        .bind(mode.mode)
        .bind(&tenant)
        .execute(&app.pool)
        .await?;
    app.refresh(&tenant);
    demo(State(app), Extension(tenant)).await
}
#[utoipa::path(get,path="/v1/demo",responses((status=200,description="Receiver mode and receipt count")))]
async fn demo(
    State(app): State<App>,
    Extension(tenant): Extension<String>,
) -> ResultApi<Json<Value>> {
    Ok(Json(
        sqlx::query_scalar(
            "SELECT jsonb_build_object('mode',mode,'receipts',(SELECT count(*) FROM receiver_state
         WHERE tenant=$1 AND received_at IS NOT NULL)) FROM receiver_modes WHERE tenant=$1",
        )
        .bind(tenant)
        .fetch_one(&app.pool)
        .await?,
    ))
}
#[utoipa::path(get,path="/v1/stream",responses((status=200,description="Tenant updates",content_type="text/event-stream")))]
async fn stream(State(app): State<App>, Extension(tenant): Extension<String>) -> impl IntoResponse {
    let updates = BroadcastStream::new(app.changes.subscribe()).filter_map(move |msg| match msg {
        Ok(t) if t != tenant => None,
        _ => Some(Ok::<_, std::convert::Infallible>(
            Event::default().data("refresh"),
        )),
    });
    Sse::new(updates).keep_alive(KeepAlive::default())
}
async fn metrics(
    State(app): State<App>,
    Extension(tenant): Extension<String>,
) -> ResultApi<String> {
    let mut out = String::new();
    for (status, count) in sqlx::query_as::<_, (String, i64)>(
        "SELECT status,count(*) FROM deliveries WHERE tenant=$1 GROUP BY status",
    )
    .bind(&tenant)
    .fetch_all(&app.pool)
    .await?
    {
        out += &format!("relay_deliveries{{status=\"{status}\"}} {count}\n");
    }
    let (age, latency): (f64, f64) = sqlx::query_as(
        "SELECT COALESCE(EXTRACT(EPOCH FROM now()-min(created_at) FILTER(WHERE next_attempt_at IS
         NOT NULL)),0)::float8, COALESCE(avg(EXTRACT(EPOCH FROM finished_at-created_at)) FILTER
         (WHERE status='delivered'),0)::float8 FROM deliveries WHERE tenant=$1",
    )
    .bind(tenant)
    .fetch_one(&app.pool)
    .await?;
    out += &format!("relay_oldest_pending_seconds {age}\nrelay_mean_delivery_seconds {latency}\n");
    Ok(out)
}
