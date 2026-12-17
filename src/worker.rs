use crate::{App, signature};

use sqlx::FromRow;
use std::time::SystemTime;
use tokio::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

#[derive(FromRow)]
struct Job {
    id: Uuid,
    tenant: String,
    event_id: String,
    endpoint_id: Uuid,
    body: Vec<u8>,
    url: String,
    key_version: i32,
    attempt_count: i32,
    lease_token: Uuid,
}

async fn claim(app: &App) -> sqlx::Result<Option<Job>> {
    let mut tx = app.pool.begin().await?;
    let enabled: Vec<_> = app.keys.iter().map(|(name, _)| name.as_str()).collect();
    // Lock a candidate endpoint only for the reservation. Use a fresh statement
    // for enforcing the per-endpoint cap after any preceding reservation commits.
    let candidate = sqlx::query_as::<_, (Uuid, Uuid, i32, String)>(
        "SELECT d.id,e.endpoint_id,d.attempt_count,d.tenant FROM deliveries d JOIN events e USING
         (tenant,event_id) JOIN endpoints p ON p.id=e.endpoint_id WHERE d.next_attempt_at<=now()
         AND d.tenant=ANY($1) AND (SELECT count(*) FROM deliveries running JOIN events ev USING
         (tenant,event_id) WHERE running.status='in_flight' AND running.next_attempt_at>now() AND
         ev.endpoint_id=e.endpoint_id)<2 ORDER BY d.next_attempt_at LIMIT 1 FOR UPDATE OF d,p SKIP
         LOCKED",
    )
    .bind(enabled)
    .fetch_optional(&mut *tx)
    .await?;
    let Some((id, endpoint, n, tenant)) = candidate else {
        return Ok(None);
    };
    let active: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM deliveries d JOIN events e USING (tenant,event_id) WHERE
         d.status='in_flight' AND d.next_attempt_at>now() AND e.endpoint_id=$1",
    )
    .bind(endpoint)
    .fetch_one(&mut *tx)
    .await?;
    if active >= 2 {
        return Ok(None);
    }
    sqlx::query(
        "UPDATE attempts SET error='lease_expired' WHERE delivery_id=$1 AND attempt_no=$2 AND
         error='in_flight'",
    )
    .bind(id)
    .bind(n)
    .execute(&mut *tx)
    .await?;
    if n == 5 {
        sqlx::query("UPDATE deliveries SET
         status='dead_letter',lease_token=NULL,last_error='lease_expired',next_attempt_at=NULL,finished_at=now()
         WHERE id=$1").bind(id).execute(&mut *tx).await?;
        tx.commit().await?;
        app.refresh(&tenant);
        tracing::warn!(%id,%tenant,"last attempt expired");
        return Ok(None);
    }
    let job=sqlx::query_as::<_,Job>(
 "UPDATE deliveries d SET
         status='in_flight',lease_token=$2,attempt_count=d.attempt_count+1,next_attempt_at=now()+interval
         '12 seconds' FROM events e JOIN endpoints p ON p.id=e.endpoint_id WHERE d.id=$1 AND
         e.tenant=d.tenant AND e.event_id=d.event_id RETURNING
         d.id,d.tenant,d.event_id,d.lease_token,d.attempt_count,e.body,e.endpoint_id,p.url,p.key_version")
 .bind(id).bind(Uuid::new_v4()).fetch_one(&mut *tx).await?;
    sqlx::query("INSERT INTO attempts(delivery_id,attempt_no,error) VALUES($1,$2,'in_flight')")
        .bind(id)
        .bind(n + 1)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(Some(job))
}
fn retry_after(s: &str) -> Option<u64> {
    s.parse::<u64>().ok().or_else(|| {
        httpdate::parse_http_date(s).ok().map(|d| {
            d.duration_since(SystemTime::now())
                .unwrap_or_default()
                .as_secs()
                + 1
        })
    })
}
fn classify(code: Option<u16>, n: i32) -> &'static str {
    match code {
        Some(200..=299) => "delivered",
        None | Some(408 | 429 | 500..=599) if n < 5 => "retry_wait",
        _ => "dead_letter",
    }
}
fn delay_ms(attempt: i32, jitter: f64, retry: Option<u64>) -> i64 {
    let cap = (1u64 << (attempt - 1)).min(60) * 1000;
    let minimum = retry.unwrap_or(0).min(365 * 86400) * 1000;
    ((jitter * cap as f64) as u64).max(minimum) as i64
}
async fn finish(
    app: &App,
    job: &Job,
    code: Option<u16>,
    retry: Option<u64>,
    duration: i64,
) -> sqlx::Result<bool> {
    let state = classify(code, job.attempt_count);
    let error = if state == "delivered" {
        None
    } else {
        Some(code.map_or_else(|| "network_error".into(), |v| format!("http_{v}")))
    };
    let delay = delay_ms(job.attempt_count, rand::random(), retry);
    let mut tx = app.pool.begin().await?;
    let updated = sqlx::query(
        "UPDATE deliveries SET status=$3,last_error=$4,lease_token=NULL, next_attempt_at=CASE WHEN
         $3='retry_wait' THEN now()+$5::bigint*interval '1 millisecond' END, finished_at=CASE WHEN
         $3<>'retry_wait' THEN now() END WHERE id=$1 AND lease_token=$2",
    )
    .bind(job.id)
    .bind(job.lease_token)
    .bind(state)
    .bind(&error)
    .bind(delay)
    .execute(&mut *tx)
    .await?;
    if updated.rows_affected() == 0 {
        return Ok(false);
    }
    sqlx::query(
        "UPDATE attempts SET response_code=$3,error=$4,duration_ms=$5 WHERE delivery_id=$1 AND
         attempt_no=$2",
    )
    .bind(job.id)
    .bind(job.attempt_count)
    .bind(code.map(i32::from))
    .bind(error)
    .bind(duration)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    app.refresh(&job.tenant);
    tracing::info!(id=%job.id,attempt=job.attempt_count,state,duration,"delivery attempt");
    Ok(true)
}
async fn send(app: &App, job: &Job) -> sqlx::Result<()> {
    let Some(secret) = app.secret(&job.tenant, job.endpoint_id, job.key_version) else {
        return Ok(());
    };
    // Never dial a URL read from the database.
    if job.url != app.url {
        return finish(app, job, Some(400), None, 0).await.map(drop);
    }
    let ts = time::OffsetDateTime::now_utc().unix_timestamp();
    let sig = signature::sign(&secret, ts, &job.event_id, &job.body);
    let start = Instant::now();
    let result = app
        .http
        .post(&app.url)
        .header("Content-Type", "application/json")
        .header("X-Endpoint-Id", job.endpoint_id.to_string())
        .header("X-Event-Id", &job.event_id)
        .header("X-Timestamp", ts)
        .header("X-Signature", sig)
        .body(job.body.clone())
        .send()
        .await;
    let code = result.as_ref().ok().map(|r| r.status().as_u16());
    let retry = result
        .ok()
        .and_then(|r| retry_after(r.headers().get("retry-after")?.to_str().ok()?));
    finish(app, job, code, retry, start.elapsed().as_millis() as i64)
        .await
        .map(drop)
}
pub async fn run(app: App, stop: CancellationToken) {
    let mut jobs = tokio::task::JoinSet::new();
    let mut tick = tokio::time::interval(Duration::from_millis(150));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        // Wait only when the queue was empty or saturated. A completion
        // frees a slot immediately, avoiding a full polling interval per pair.
        tokio::select! {
            _ = stop.cancelled() => break,
            result = jobs.join_next(), if !jobs.is_empty() => {
                if !matches!(result, Some(Ok(Ok(())))) {
                    tracing::error!("delivery task failed");
                }
            }
            _ = tick.tick() => {}
        }
        while jobs.len() < 8 && !stop.is_cancelled() {
            match claim(&app).await {
                Ok(Some(job)) => {
                    app.refresh(&job.tenant);
                    let worker = app.clone();
                    jobs.spawn(async move { send(&worker, &job).await });
                }
                Ok(None) => break,
                Err(e) => {
                    tracing::error!(%e,"claim failed");
                    break;
                }
            }
        }
    }
    while jobs.join_next().await.is_some() {}
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn policy() {
        assert_eq!(classify(Some(400), 1), "dead_letter");
        assert_eq!(classify(Some(302), 1), "dead_letter");
        assert_eq!(classify(Some(503), 5), "dead_letter");
        assert_eq!(classify(Some(429), 1), "retry_wait");
        assert_eq!(classify(Some(204), 5), "delivered");
        assert_eq!(classify(None, 1), "retry_wait");
        assert_eq!(delay_ms(2, 0.5, None), 1000);
        assert_eq!(delay_ms(3, 0.7, retry_after("5")), 5000);
    }
}
