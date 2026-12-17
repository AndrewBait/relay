import { useState } from "react";
import {
  mountProduct,
  request,
  time,
  Channel,
  DeliveryLight,
  useData,
  useAction,
  short,
} from "./shell";
import { ChevronsRight, RotateCcw, Plus, LockKeyhole } from "lucide-react";
import { Rail, Signal } from "./sidebar";
import "@fontsource-variable/hanken-grotesk";
import "@fontsource-variable/spline-sans-mono";
import "./relay.css";

type Endpoint = { id: string; name: string; url: string };
type Delivery = {
  id: string;
  event_id: string;
  event_type: string;
  status: string;
  attempt_count: number;
  created_at: string;
  last_error: string | null;
  next_attempt_at: string | null;
  replay_of: string | null;
  finished_at: string | null;
  attempts?: {
    attempt_no: number;
    response_code: number | null;
    duration_ms: number | null;
    error: string | null;
    created_at: string;
  }[];
};
function Relay() {
  const [selected, setSelected] = useState(""),
    [filter, setFilter] = useState(""),
    [secret, setSecret] = useState("");
  const endpoints = useData<Endpoint[]>("endpoints"),
    demo = useData<{ mode: string; receipts: number }>("demo"),
    q = useData<Delivery[]>("deliveries");
  const items = q.data || [],
    { run, busy, feedback } = useAction();
  const filtered = items.filter((i) =>
    [i.id, i.event_id, i.status, i.event_type]
      .join(" ")
      .toLowerCase()
      .includes(filter.toLowerCase()),
  );
  const id = selected || filtered[0]?.id;
  const detail = useData<Delivery>(id ? "deliveries/" + id : "");
  const queued = items.filter((d) =>
    ["pending", "in_flight", "retry_wait"].includes(d.status),
  ).length;
  const dead = items.filter((d) => d.status === "dead_letter").length;
  return (
    <div className="workspace">
      <Rail />
      <main id="dispatch">
        <div className="command-bar">
          <h1>Webhook console</h1>
          <span className="local">
            <i />
            Local sandbox
          </span>
        </div>
        <div className="stack">
          <div className="grid2">
            <Channel
              title="Dispatch event"
              right={
                <span className="meta lock">
                  <LockKeyhole /> HMAC-SHA256
                </span>
              }
            >
              <form
                onSubmit={(e) => {
                  e.preventDefault();
                  const f = new FormData(e.currentTarget);
                  run(async () => {
                    const result = await request(
                      "events",
                      {
                        endpoint_id: f.get("endpoint"),
                        event: {
                          event_id: "evt_" + crypto.randomUUID(),
                          type: f.get("type"),
                          occurred_at: new Date().toISOString(),
                          data: JSON.parse(String(f.get("data"))),
                        },
                      },
                      "POST",
                    );
                    setFilter("");
                    setSelected(result.delivery_id);
                  }, "Event accepted. Follow the attempts below.");
                }}
              >
                <div className="route">
                  <span>POST</span> /v1/events
                </div>
                <label>
                  Destination
                  <select required name="endpoint">
                    {endpoints.data?.map((x) => (
                      <option key={x.id} value={x.id}>
                        {x.name}
                      </option>
                    ))}
                  </select>
                </label>
                <label>
                  Event type
                  <input
                    name="type"
                    required
                    maxLength={80}
                    defaultValue="order.created"
                  />
                </label>
                <label className="wide">
                  Payload · JSON
                  <textarea
                    spellCheck={false}
                    rows={4}
                    name="data"
                    required
                    defaultValue={
                      '{\n  "order_id": "ord_024",\n  "amount_minor": 4200\n}'
                    }
                  />
                </label>
                <button
                  disabled={busy || !endpoints.data?.length}
                  className="primary"
                >
                  <span>Send event</span>
                  <ChevronsRight aria-hidden="true" />
                </button>
              </form>
            </Channel>
            <Channel
              title="Receiver"
              right={demo.data && <DeliveryLight value={demo.data.mode} />}
            >
              <Signal mode={demo.data?.mode} />
              <div className="pad receiver">
                <div className="rail-label">Response mode</div>
                <div className="row">
                  {["healthy", "flaky", "down"].map((mode) => (
                    <button
                      key={mode}
                      aria-pressed={mode === demo.data?.mode}
                      className={mode === demo.data?.mode ? "selected" : ""}
                      disabled={busy}
                      onClick={() =>
                        run(() => request("demo", { mode }, "POST"))
                      }
                    >
                      {mode}
                    </button>
                  ))}
                </div>
                <p style={{ paddingInline: 0 }}>
                  {demo.data?.mode === "flaky"
                    ? "Returns 503 twice per new event, then 204. Watch the worker retry."
                    : demo.data?.mode === "down"
                      ? "Returns 503. Five failed attempts move a delivery to the dead-letter queue."
                      : "Accepts valid signed events immediately."}
                </p>
                <div className="tally">
                  <div>
                    <span>Receipts</span>
                    <b>{demo.data?.receipts ?? "—"}</b>
                  </div>
                  <div>
                    <span>Queued</span>
                    <b>{queued}</b>
                  </div>
                  <div>
                    <span>Dead letters</span>
                    <b>{dead}</b>
                  </div>
                </div>
              </div>
            </Channel>
          </div>
          {feedback}
          {(q.error || endpoints.error || demo.error || detail.error) && (
            <p role="alert">Could not refresh relay data.</p>
          )}
          <div className="history" id="events">
            <Channel
              title="Delivery log"
              right={
                <input
                  type="search"
                  aria-label="Filter deliveries"
                  placeholder="Search ID, type or status…"
                  value={filter}
                  onChange={(e) => {
                    setSelected("");
                    setFilter(e.target.value);
                  }}
                />
              }
            >
              {filtered.length ? (
                <div
                  className="scroll delivery-list"
                  tabIndex={0}
                  role="region"
                  aria-label="Recent deliveries"
                >
                  <table>
                    <thead>
                      <tr>
                        {[
                          "Received",
                          "Event ID",
                          "Type",
                          "Status",
                          "Attempts",
                          "Trace",
                        ].map((t) => (
                          <th key={t}>{t}</th>
                        ))}
                      </tr>
                    </thead>
                    <tbody>
                      {filtered.map((d) => (
                        <tr key={d.id}>
                          <td>{time(d.created_at)}</td>
                          <td title={d.event_id}>{short(d.event_id)}…</td>
                          <td>{d.event_type}</td>
                          <td>
                            <DeliveryLight value={d.status} />
                          </td>
                          <td>{d.attempt_count}</td>
                          <td>
                            <button
                              className={id === d.id ? "selected" : ""}
                              aria-pressed={id === d.id}
                              onClick={() => setSelected(d.id)}
                            >
                              Inspect
                            </button>
                          </td>
                        </tr>
                      ))}
                    </tbody>
                  </table>
                </div>
              ) : (
                <p>
                  {!q.data
                    ? "Loading…"
                    : filter
                      ? "No matching deliveries."
                      : "No deliveries yet. Dispatch your first event."}
                </p>
              )}
            </Channel>
            {detail.data && (
              <Channel
                title={"Trace / " + short(detail.data.id)}
                right={
                  <button
                    disabled={busy}
                    onClick={() =>
                      run(async () => {
                        const replay = await request(
                          "deliveries/" + id + "/replays",
                          undefined,
                          "POST",
                        );
                        setFilter("");
                        setSelected(replay.delivery_id);
                      }, "Replay queued.")
                    }
                  >
                    <RotateCcw />
                    Replay
                  </button>
                }
              >
                <div className="pad">
                  <div>
                    Event <code>{detail.data.event_id}</code> ·{" "}
                    {detail.data.last_error || detail.data.status}
                  </div>
                  <div className="muted">
                    Delivery <code>{detail.data.id}</code>
                  </div>
                  {detail.data.replay_of && (
                    <div className="muted">
                      Replay of <code>{detail.data.replay_of}</code>
                    </div>
                  )}
                  {detail.data.status === "retry_wait" && (
                    <div>Next retry · {time(detail.data.next_attempt_at)}</div>
                  )}
                  {detail.data.finished_at && (
                    <div>
                      Finished · {time(detail.data.finished_at)} ·{" "}
                      {Math.max(
                        0,
                        Date.parse(detail.data.finished_at) -
                          Date.parse(detail.data.created_at),
                      )}{" "}
                      ms end to end
                    </div>
                  )}
                </div>
                <div className="scroll">
                  <table>
                    <thead>
                      <tr>
                        <th>Attempt</th>
                        <th>Time</th>
                        <th>HTTP</th>
                        <th>Duration</th>
                        <th>Error</th>
                      </tr>
                    </thead>
                    <tbody>
                      {detail.data.attempts?.map((a) => (
                        <tr key={a.attempt_no}>
                          <td>#{a.attempt_no}</td>
                          <td>{time(a.created_at)}</td>
                          <td>{a.response_code ?? "—"}</td>
                          <td>
                            {a.duration_ms === null
                              ? "—"
                              : a.duration_ms + " ms"}
                          </td>
                          <td>{a.error || "—"}</td>
                        </tr>
                      ))}
                    </tbody>
                  </table>
                </div>
              </Channel>
            )}
          </div>
          <div id="endpoints">
            <Channel title="Endpoints">
              {endpoints.data?.map((x) => (
                <div className="tools" key={x.id}>
                  <span>{x.name}</span>
                  <code>{x.url}</code>
                  <button
                    disabled={busy}
                    onClick={() => {
                      if (
                        confirm("Replace the signing key for " + x.name + "?")
                      )
                        run(async () =>
                          setSecret(
                            (
                              await request(
                                "endpoints/" + x.id + "/rotate",
                                undefined,
                                "POST",
                              )
                            ).secret,
                          ),
                        );
                    }}
                  >
                    Rotate key
                  </button>
                </div>
              ))}
              <form
                onSubmit={(e) => {
                  e.preventDefault();
                  const f = new FormData(e.currentTarget);
                  run(async () =>
                    setSecret(
                      (
                        await request(
                          "endpoints",
                          {
                            name: f.get("name"),
                            url: endpoints.data?.[0]?.url,
                          },
                          "POST",
                        )
                      ).secret,
                    ),
                  );
                }}
              >
                <label>
                  Local receiver alias
                  <input
                    required
                    name="name"
                    maxLength={64}
                    placeholder="Billing"
                  />
                </label>
                <button disabled={busy || !endpoints.data?.length}>
                  <Plus />
                  Add endpoint
                </button>
              </form>
              {secret && (
                <div className="pad">
                  <p>Save this signing key now.</p>
                  <code>{secret}</code>
                  <button onClick={() => setSecret("")}>Dismiss</button>
                </div>
              )}
            </Channel>
          </div>
        </div>
        <div className="mobile-resources">
          <a href="/relay/docs">API docs ↗</a>
          <a href="/relay/metrics">Metrics ↗</a>
        </div>
      </main>
    </div>
  );
}
mountProduct(<Relay />);
