# Relay local burst experiment

**Question.** Does a fixed polling delay leave queued deliveries waiting after a worker slot becomes available?

## Method

On an Apple M3 Mac with 16 GiB of RAM, run PostgreSQL on loopback, build the debug binary with Rust 1.100.1 and invoke k6 v2.0.0 against isolated local ports. These short experiments share hardware with the client and database. They characterize the scheduling change, not production capacity.

For one acceptance burst, start a fresh demo with `./run.sh`, leave the receiver healthy and run the following in a second shell. Use an empty demo database for each burst because the test reuses event IDs. The integrated benchmark harness also collected process samples and database completion times for the historical results below.

```sh
RELAY_PORT=8131 RELAY_LOAD_KEY="$(cat .local/key)" k6 run --no-usage-report bench/accept.js
```

Each run creates a fresh PostgreSQL schema in the test database. Ten virtual users submit a total of 60 distinct events to one endpoint in healthy mode without warmup. The test requires HTTP 202 for every POST, 60 unique receipts and exactly one successful attempt per delivery. The runner disables k6 usage reports and hardcodes the loopback host.

Acceptance uses k6 HTTP timing. Delivery latency measures from creation of the database job to its terminal update, including queue wait. Delivery percentiles use nearest rank. The process sampler records RSS and CPU via macOS ps roughly every 50 ms. These samples exclude PostgreSQL, the browser, k6, and the gateway. Short spikes can be missed.

## Observations

All six bursts completed with 60 accepted events and 60 successful receipts per run. Values are milliseconds except for the last two columns.

| Scheduling | Run | API median / p95 / p99 | Delivery p50 / p95 / p99 | Peak sampled MiB | Peak sampled CPU |
|---|---:|---|---|---:|---:|
| Timer only | 1 | 3.65 / 51.03 / 55.85 | 678.41 / 1871.81 / 2172.79 | 15.11 | 73.0% |
| Timer only | 2 | 3.42 / 49.15 / 52.41 | 522.99 / 1527.83 / 1677.59 | 15.14 | 69.0% |
| Timer only | 3 | 10.70 / 87.54 / 89.11 | 1335.70 / 2497.08 / 2711.62 | 15.25 | 82.7% |
| Completion or timer | 1 | 3.40 / 47.19 / 49.91 | 115.50 / 136.04 / 138.59 | 15.05 | 85.5% |
| Completion or timer | 2 | 3.42 / 47.01 / 49.65 | 68.27 / 80.37 / 82.76 | 15.12 | 91.5% |
| Completion or timer | 3 | 3.18 / 44.47 / 48.43 | 94.32 / 112.40 / 115.13 | 15.14 | 88.5% |

The initial scheduler refilled worker slots on a 150 ms timer. Only two jobs could run per endpoint, so a burst could leave both slots idle until another tick. In the current implementation, a completed job also triggers a queue check. The timer still wakes idle workers to discover fresh events and delayed retries. The delivery p95 dropped sharply in these trials. CPU samples were higher during the short optimized bursts. A longer run on a dedicated machine would be needed to compare total CPU cost.

The runner exercises the current implementation only. The initial measurements were taken during development before the scheduling change. No baseline executable, commit snapshot or production traffic is included.
