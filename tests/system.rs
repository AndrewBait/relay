use relay::{App, api, receiver, worker};
use reqwest::Client;
use serde_json::{Value, json};
use sqlx::{PgPool, postgres::PgPoolOptions};
use std::time::Duration;
use tokio::{
    net::TcpListener,
    time::{sleep, timeout},
};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

const KEY: &str = "only-a-test-credential";
const SECONDARY: &str = "only-for-secondary-user";
const ENDPOINT: &str = "00000000-0000-0000-0000-000000000001";

struct Lab {
    app: App,
    base: String,
    webhook: String,
    http: Client,
    pool: PgPool,
    schema: String,
}

impl Lab {
    async fn start() -> Self {
        Self::with_receiver(None).await
    }

    async fn with_receiver(custom: Option<axum::Router>) -> Self {
        let db = std::env::var("DATABASE_URL")
            .expect("set DATABASE_URL to an isolated relay_test database");
        assert!(
            db.ends_with("_test"),
            "use a test database with suffix _test"
        );
        let schema = format!("relay_{}", Uuid::new_v4().simple());
        let admin = PgPool::connect(&db).await.unwrap();
        // Schema identifiers are generated entirely from UUID hex digits above.
        sqlx::query(sqlx::AssertSqlSafe(format!("CREATE SCHEMA {schema}")))
            .execute(&admin)
            .await
            .unwrap();
        admin.close().await;
        let path = format!("SET search_path TO {schema}");
        let pool = PgPoolOptions::new()
            .after_connect(move |c, _| {
                let path = path.clone();
                Box::pin(async move {
                    sqlx::query(sqlx::AssertSqlSafe(path)).execute(c).await?;
                    Ok(())
                })
            })
            .connect(&db)
            .await
            .unwrap();
        let api_socket = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let demo_socket = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", api_socket.local_addr().unwrap());
        let webhook = format!("http://{}/webhook", demo_socket.local_addr().unwrap());
        let app = App::new(
            pool.clone(),
            KEY.into(),
            Some(SECONDARY.into()),
            demo_socket.local_addr().unwrap().port(),
        )
        .await
        .unwrap();
        let server = api(app.clone());
        let receiver = custom.unwrap_or_else(|| receiver::router(app.clone()));
        tokio::spawn(async move { axum::serve(api_socket, server).await.unwrap() });
        tokio::spawn(async move { axum::serve(demo_socket, receiver).await.unwrap() });
        Self {
            app,
            base,
            webhook,
            http: Client::builder().no_proxy().build().unwrap(),
            pool,
            schema,
        }
    }
    fn event(&self, id: &str) -> reqwest::RequestBuilder {
        self.submission(id, "demo-key", ENDPOINT, KEY)
    }
    fn submission(
        &self,
        id: &str,
        key: &str,
        endpoint: &str,
        token: &str,
    ) -> reqwest::RequestBuilder {
        let event = json!({
            "event_id":id,"type":"transfer.completed.v1",
            "occurred_at":"2026-01-01T00:00:00Z","data":{"currency":"BRL"}
        });
        self.http
            .post(format!("{}/v1/events", self.base))
            .bearer_auth(token)
            .header("Idempotency-Key", key)
            .json(&json!({"endpoint_id":endpoint,"event":event}))
    }
    async fn get(&self, path: &str) -> Value {
        self.http
            .get(format!("{}{path}", self.base))
            .bearer_auth(KEY)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap()
    }
    async fn wait(&self, path: &str, status: &str) -> Value {
        timeout(Duration::from_secs(6), async {
            loop {
                let v = self.get(path).await;
                if v["status"] == status {
                    return v;
                }
                sleep(Duration::from_millis(30)).await;
            }
        })
        .await
        .unwrap()
    }
    async fn cleanup(self) {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "DROP SCHEMA {} CASCADE",
            self.schema
        )))
        .execute(&self.pool)
        .await
        .unwrap();
        self.pool.close().await;
    }
}

#[tokio::test]
async fn security_contract_and_isolation() {
    let lab = Lab::start().await;
    assert!(lab.get("/openapi.json").await["paths"]["/v1/events"]["post"].is_object());
    assert_eq!(
        lab.http
            .get(format!("{}/v1/deliveries", lab.base))
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    assert_eq!(
        lab.http
            .post(&lab.webhook)
            .body("unsigned")
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    assert_eq!(lab.event("invalid.id").send().await.unwrap().status(), 400);
    let endpoints = format!("{}/v1/endpoints", lab.base);
    for bad in ["https://example.invalid", "http://127.0.0.1:8101/metrics"] {
        assert_eq!(
            lab.http
                .post(&endpoints)
                .bearer_auth(KEY)
                .json(&json!({"name":"fake","url":bad}))
                .send()
                .await
                .unwrap()
                .status(),
            400
        );
    }
    let target: Value = lab
        .http
        .post(&endpoints)
        .bearer_auth(KEY)
        .json(&json!({"name":"safe","url":lab.webhook}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let secret = target["secret"].as_str().unwrap();
    assert!(!lab.get("/v1/endpoints").await.to_string().contains(secret));
    let rotated: Value = lab
        .http
        .post(format!(
            "{endpoints}/{}/rotate",
            target["id"].as_str().unwrap()
        ))
        .bearer_auth(KEY)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_ne!(rotated["secret"].as_str().unwrap(), secret);
    let ack: Value = lab
        .event("evt_1")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let delivery = format!(
        "{}/v1/deliveries/{}",
        lab.base,
        ack["delivery_id"].as_str().unwrap()
    );
    assert_eq!(
        lab.http
            .get(&delivery)
            .bearer_auth(SECONDARY)
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    assert_eq!(
        lab.http
            .post(format!("{delivery}/replays"))
            .bearer_auth(SECONDARY)
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    assert_eq!(lab.get("/v1/deliveries").await.as_array().unwrap().len(), 1);
    lab.cleanup().await;
}

#[tokio::test]
async fn concurrent_submission_restart_and_replay() {
    let lab = Lab::start().await;
    let (a, b) = tokio::join!(lab.event("evt_1").send(), lab.event("evt_1").send());
    let a = a.unwrap();
    let b = b.unwrap();
    assert_eq!(a.status(), 202);
    assert_eq!(b.status(), 202);
    let ack: Value = a.json().await.unwrap();
    assert_eq!(ack, b.json::<Value>().await.unwrap());
    assert_eq!(lab.event("changed").send().await.unwrap().status(), 409);
    let path = format!("/v1/deliveries/{}", ack["delivery_id"].as_str().unwrap());
    let stop = CancellationToken::new();
    let task = tokio::spawn(worker::run(lab.app.clone(), stop.clone()));
    lab.wait(&path, "retry_wait").await;
    stop.cancel();
    task.await.unwrap();
    let cancel = CancellationToken::new();
    let one = tokio::spawn(worker::run(lab.app.clone(), cancel.clone()));
    let two = tokio::spawn(worker::run(lab.app.clone(), cancel.clone()));
    let complete = lab.wait(&path, "delivered").await;
    assert_eq!(complete["attempt_count"], 3);
    let responses: Vec<_> = complete["attempts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["response_code"].as_i64().unwrap())
        .collect();
    assert_eq!(responses, vec![503, 503, 204]);
    let replay: Value = lab
        .http
        .post(format!("{}{path}/replays", lab.base))
        .bearer_auth(KEY)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let replayed = lab
        .wait(
            &format!("/v1/deliveries/{}", replay["delivery_id"].as_str().unwrap()),
            "delivered",
        )
        .await;
    assert_eq!(replayed["replay_of"], ack["delivery_id"]);
    assert_eq!(lab.get("/v1/demo").await["receipts"], 1);
    let metrics = lab
        .http
        .get(format!("{}/metrics", lab.base))
        .bearer_auth(KEY)
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(metrics.contains("relay_mean_delivery_seconds"));
    cancel.cancel();
    one.await.unwrap();
    two.await.unwrap();
    lab.cleanup().await;
}

#[tokio::test]
async fn down_receiver_dead_letters_and_recovery() {
    let lab = Lab::start().await;
    let mode = format!("{}/v1/demo", lab.base);
    let apply = |name: &str| {
        lab.http
            .post(&mode)
            .bearer_auth(KEY)
            .json(&json!({"mode":name}))
            .send()
    };
    assert_eq!(apply("down").await.unwrap().status(), 200);
    let ack: Value = lab
        .event("evt_2")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let path = format!("/v1/deliveries/{}", ack["delivery_id"].as_str().unwrap());
    let stop = CancellationToken::new();
    let task = tokio::spawn(worker::run(lab.app.clone(), stop.clone()));
    // Advance only the test queue's persisted schedule to avoid real backoff waits.
    for _ in 0..80 {
        sqlx::query("UPDATE deliveries SET next_attempt_at=now() WHERE status='retry_wait'")
            .execute(&lab.pool)
            .await
            .unwrap();
        if lab.get(&path).await["status"] == "dead_letter" {
            break;
        }
        sleep(Duration::from_millis(30)).await;
    }
    let done = lab.wait(&path, "dead_letter").await;
    assert_eq!(done["attempt_count"], 5);
    assert_eq!(lab.get("/v1/demo").await["receipts"], 0);
    assert_eq!(apply("healthy").await.unwrap().status(), 200);
    let replay: Value = lab
        .http
        .post(format!("{}{path}/replays", lab.base))
        .bearer_auth(KEY)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    lab.wait(
        &format!("/v1/deliveries/{}", replay["delivery_id"].as_str().unwrap()),
        "delivered",
    )
    .await;
    assert_eq!(lab.get("/v1/demo").await["receipts"], 1);
    stop.cancel();
    task.await.unwrap();
    lab.cleanup().await;
}

#[tokio::test]
async fn expired_lease_recovery_fences_late_completion() {
    let lab = Lab::start().await;
    let ack: Value = lab
        .event("evt_3")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let path = format!("/v1/deliveries/{}", ack["delivery_id"].as_str().unwrap());
    let mut lock = lab.pool.begin().await.unwrap();
    sqlx::query("UPDATE receiver_modes SET mode='healthy'")
        .execute(&mut *lock)
        .await
        .unwrap();
    lock.commit().await.unwrap();
    // Delay the receiver's effect until a second reservation has been issued.
    let mut lock = lab.pool.begin().await.unwrap();
    sqlx::query("LOCK TABLE receiver_state IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *lock)
        .await
        .unwrap();
    let stop = CancellationToken::new();
    let task = tokio::spawn(worker::run(lab.app.clone(), stop.clone()));
    lab.wait(&path, "in_flight").await;
    let rotation = lab
        .http
        .post(format!("{}/v1/endpoints/{ENDPOINT}/rotate", lab.base))
        .bearer_auth(KEY)
        .send()
        .await
        .unwrap();
    assert_eq!(rotation.status(), 409);
    sqlx::query("UPDATE deliveries SET next_attempt_at=now() WHERE status='in_flight'")
        .execute(&lab.pool)
        .await
        .unwrap();
    timeout(Duration::from_secs(2), async {
        while lab.get(&path).await["attempt_count"] != 2 {
            sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    lock.commit().await.unwrap();
    let complete = lab.wait(&path, "delivered").await;
    stop.cancel();
    task.await.unwrap();
    assert_eq!(complete["attempts"][0]["error"], "lease_expired");
    assert_eq!(complete["attempts"][1]["response_code"], 204);
    assert_eq!(lab.get("/v1/demo").await["receipts"], 1);
    lab.cleanup().await;
}

#[tokio::test]
async fn quota_rejects_before_commit() {
    let lab = Lab::start().await;
    // Set the fixture count at the ceiling. Retry setup if a second rolls over.
    let mut blocked = false;
    for _ in 0..3 {
        sqlx::query("INSERT INTO quotas(tenant,bucket,count) VALUES('sandbox-1',date_trunc('second',now()),100)
         ON CONFLICT (tenant) DO UPDATE SET bucket=excluded.bucket,count=excluded.count").execute(&lab.pool).await.unwrap();
        let status = lab.event("quota").send().await.unwrap().status();
        if status == 429 {
            blocked = true;
            break;
        }
        assert_eq!(status, 202);
    }
    assert!(blocked);
    // Quota checks must not affect other tenants.
    let second = lab
        .submission(
            "quota",
            "demo-key",
            &Uuid::from_u128(2).to_string(),
            SECONDARY,
        )
        .send()
        .await
        .unwrap();
    assert_eq!(second.status(), 202);
    lab.cleanup().await;
}

#[tokio::test]
async fn slow_endpoint_does_not_starve_neighbors_and_retry_after_is_respected() {
    use axum::{
        Router,
        http::{HeaderMap, StatusCode},
        response::IntoResponse,
        routing::post,
    };
    use std::sync::Arc;
    use tokio::sync::Semaphore;

    // The controlled fixture blocks one endpoint until the second makes progress.
    let gate = Arc::new(Semaphore::new(0));
    let fixture = gate.clone();
    let mock = Router::new().route(
        "/webhook",
        post(move |headers: HeaderMap| {
            let fixture = fixture.clone();
            async move {
                let event = headers["x-event-id"].to_str().unwrap();
                match event {
                    "bad" => StatusCode::BAD_REQUEST.into_response(),
                    "limited" => {
                        (StatusCode::TOO_MANY_REQUESTS, [("retry-after", "60")]).into_response()
                    }
                    _ => {
                        if event.starts_with("slow") {
                            fixture.acquire().await.unwrap().forget();
                        }
                        StatusCode::NO_CONTENT.into_response()
                    }
                }
            }
        }),
    );
    let lab = Lab::with_receiver(Some(mock)).await;
    let mut paths = Vec::new();
    for id in ["slow1", "slow2", "slow3", "fast", "bad", "limited"] {
        let (target, key) = if id.starts_with("slow") {
            (ENDPOINT.to_string(), KEY)
        } else {
            (Uuid::from_u128(2).to_string(), SECONDARY)
        };
        let result: Value = lab
            .submission(id, id, &target, key)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        paths.push(format!(
            "/v1/deliveries/{}",
            result["delivery_id"].as_str().unwrap()
        ));
    }
    let stop = CancellationToken::new();
    let task = tokio::spawn(worker::run(lab.app.clone(), stop.clone()));
    timeout(Duration::from_secs(2),async {
        loop{
            let fast:bool=sqlx::query_scalar("SELECT status='delivered' FROM deliveries WHERE event_id='fast'").fetch_one(&lab.pool).await.unwrap();
            let limited:bool=sqlx::query_scalar("SELECT status='retry_wait' AND next_attempt_at>now()+interval '55 seconds' FROM deliveries WHERE event_id='limited'").fetch_one(&lab.pool).await.unwrap();
            let rejected:bool=sqlx::query_scalar("SELECT status='dead_letter' AND attempt_count=1 FROM deliveries WHERE event_id='bad'").fetch_one(&lab.pool).await.unwrap();
            if fast && limited && rejected {break}
            sleep(Duration::from_millis(15)).await;
        }
    }).await.unwrap();
    let slow = lab.get("/v1/deliveries").await;
    let active = slow
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["status"] == "in_flight")
        .count();
    assert_eq!(active, 2);
    gate.add_permits(3);
    for path in &paths[..3] {
        lab.wait(path, "delivered").await;
    }
    stop.cancel();
    task.await.unwrap();
    lab.cleanup().await;
}
