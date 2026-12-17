# Relay — durable webhook delivery

Relay is a local Rust service for exploring **what happens when a receiver handles a request but the acknowledgement gets lost**. A successful API response means PostgreSQL committed the job. Workers send signed requests later. The receiver persists the business effect once per tenant and event ID, even if the sender retries.

```text
Producer → Axum → PostgreSQL → Tokio workers → Local receiver
                     ↑              │               │
                     └── attempts ──┘           receipts
```

![Relay console](preview.png)

## Run locally

This folder contains the Rust service, PostgreSQL migrations, React UI, local session gateway and tests. Use macOS or Linux with Rustup, Node 26 LTS, npm, OpenSSL, curl and PostgreSQL 17 client and server tools in PATH. Run as a regular user.

```sh
./run.sh
```

Open [the dashboard](http://127.0.0.1:8331/relay/) and enter the key in `.local/session`. The [API explorer](http://127.0.0.1:8331/relay/docs) uses the same session. The UI listens on loopback port 8331, the Rust API on 8131 and a dedicated PostgreSQL cluster on 55531. The launcher applies migrations and keeps local data in `.local/pg`. Press Ctrl+C to stop. Use `./run.sh run` to reuse the last build. Keep `.local` private. This gateway is intended for local demos only.

Run `./run.sh test` while the demo is stopped to run the Rust suites against a separate test database. For just the frontend build, run `npm ci && npm run build`. The API key used for direct loopback calls is in `.local/key`.

## Demo

1. Select **flaky** and send a new event. Inspect the attempt timeline for 503 → 503 → 204.
2. Replay the same delivery. Its new trace links to the original. The unique receipt count stays unchanged.
3. Select **down**, send a new event and wait for the fifth failed attempt. Switch to **healthy**, then replay the dead letter. The original failed trace remains available.

The receiver runs on port 8231. Endpoints are aliases for this controlled loopback destination. Proxies and redirects are disabled. When running the binary directly, provide `DATABASE_URL` and `API_KEY`. `RELAY_SECONDARY_KEY` enables a separate sandbox with its own quota.

## API example

With the API key loaded into your local shell, send this synthetic event. Repeating the exact request returns the original delivery ID. Changing the body while keeping the same key returns 409.

```sh
API_KEY=$(cat .local/key)
curl -sS http://127.0.0.1:8131/v1/events \
  -H "Authorization: Bearer $API_KEY" \
  -H 'Content-Type: application/json' \
  -H 'Idempotency-Key: demo-order-1' \
  --data '{"endpoint_id":"00000000-0000-0000-0000-000000000001","event":{"event_id":"order_1","type":"order.created","occurred_at":"2026-12-16T12:00:00Z","data":{"amount_minor":20000}}}'
```

The [OpenAPI document](http://127.0.0.1:8131/openapi.json) lists operations. Use authenticated `GET /metrics` for current delivery counts, the oldest queued age and mean end-to-end time. SSE clients receive a refresh signal and read the persisted timeline via the API. The delivery list shows the newest 200 rows.

## Operational limits

This is a synthetic demonstration. Queue and receiver state use distinct tables in the same PostgreSQL database. They share a failure domain. Workers enforce eight concurrent sends per process and two per endpoint. At most five attempts are scheduled per delivery. A destination can remain unavailable beyond this budget. There is no global ordering guarantee. Data has no automatic retention policy. Do not submit sensitive content.

[Architecture and decisions (PT-BR)](ARQUITETURA.md) · [Verification plan (PT-BR)](TESTES.md)

[Reproduce the local k6 experiment and inspect delivery timings](BENCHMARK.md)

## Continuous integration

[GitHub Actions](.github/workflows/ci.yml) builds the dashboard, checks the gateway syntax and runs rustfmt, Clippy and the Rust test suite with a disposable PostgreSQL 17 database on pushes to `main` and pull requests.
