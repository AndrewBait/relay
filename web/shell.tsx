import { useEffect, useState, type ReactNode } from "react";
import { createRoot } from "react-dom/client";
import {
  QueryClient,
  QueryClientProvider,
  useQuery,
} from "@tanstack/react-query";
import {
  ChevronsRight,
  Braces,
  RadioTower,
  ListTree,
  Workflow,
  Webhook,
} from "lucide-react";
import { Signal, RelayMark } from "./sidebar";
import "@fontsource/ibm-plex-mono/latin-400.css";
import "@fontsource/ibm-plex-mono/latin-600.css";

export const app = document.body.dataset.app!;
const cache = new QueryClient({
  defaultOptions: {
    queries: {
      retry: false,
      refetchInterval: 4000,
      refetchOnWindowFocus: true,
    },
  },
});
export const refresh = () => cache.invalidateQueries();
export function useData<T>(path: string) {
  return useQuery<T>({
    queryKey: [path],
    queryFn: () => request(path),
    enabled: !!path,
  });
}
export async function request(
  path: string,
  body?: unknown,
  method = "GET",
  key = crypto.randomUUID(),
) {
  const r = await fetch("/" + app + "/v1/" + path, {
    method,
    headers: { "Content-Type": "application/json", "Idempotency-Key": key },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  const text = await r.text();
  let result;
  try {
    result = JSON.parse(text);
  } catch {
    result = text;
  }
  if (!r.ok)
    throw Error(
      result?.error ||
        result?.message ||
        text ||
        "Request failed (" + r.status + ")",
    );
  return result;
}
export function useAction() {
  const [busy, setBusy] = useState(false),
    [error, setError] = useState(""),
    [notice, setNotice] = useState("");
  async function run(fn: () => Promise<unknown>, message = "") {
    if (busy) return;
    setBusy(true);
    setError("");
    setNotice("");
    try {
      await fn();
      setNotice(message);
      await refresh();
    } catch (err) {
      setError((err as Error).message);
    } finally {
      setBusy(false);
    }
  }
  return {
    run,
    busy,
    feedback: (
      <>
        {error && <p role="alert">{error}</p>}
        {notice && <p role="status">{notice}</p>}
      </>
    ),
  };
}
export function time(s: string | null) {
  return s
    ? new Date(s).toLocaleString("en-GB", {
        month: "short",
        day: "numeric",
        hour: "2-digit",
        minute: "2-digit",
        second: "2-digit",
      })
    : "—";
}
export const short = (s: string) => s.slice(0, 8);
export function DeliveryLight({ value }: { value: string }) {
  return (
    <span className={"state " + value}>
      <i />
      {value.replaceAll("_", " ")}
    </span>
  );
}
export function Channel({
  title,
  right,
  children,
}: {
  title: string;
  right?: ReactNode;
  children: ReactNode;
}) {
  const Glyph =
    title === "Dispatch event"
      ? Braces
      : title === "Receiver"
        ? RadioTower
        : title === "Delivery log"
          ? ListTree
          : title === "Endpoints"
            ? Webhook
            : Workflow;
  return (
    <section className="module">
      <header>
        <div className="channel">
          <Glyph aria-hidden="true" />
          <h2>{title}</h2>
        </div>
        {right}
      </header>
      {children}
    </section>
  );
}
function Session({ children }: { children: ReactNode }) {
  const login = async (token: string) => {
    const r = await fetch("/session", {
      method: "POST",
      headers: { "X-Local-Session": token },
    });
    if (!r.ok) throw Error("Invalid session key");
    await refresh();
  };
  const [token, setToken] = useState(""),
    act = useAction();
  const auth = useQuery({
    queryKey: ["session"],
    queryFn: async () => {
      const r = await fetch("/" + app + "/health/ready");
      return r.status;
    },
    refetchInterval: 10000,
  });
  useEffect(() => {
    if (location.hash.startsWith("#key=")) {
      const t = location.hash.slice(5);
      history.replaceState(null, "", location.pathname);
      act.run(() => login(t));
    }
  }, []);
  useEffect(() => {
    if (auth.data !== 200) return;
    const stream = new EventSource("/" + app + "/v1/stream");
    let timer = 0;
    stream.onmessage = () => {
      if (!timer)
        timer = window.setTimeout(() => {
          refresh();
          timer = 0;
        }, 200);
    };
    return () => {
      stream.close();
      clearTimeout(timer);
    };
  }, [auth.data]);
  if (auth.data === 401)
    return (
      <main className="unlock">
        <div className="wordmark">
          <RelayMark />
          Relay<small>Local sandbox</small>
        </div>
        <Signal />
        <form
          onSubmit={(e) => {
            e.preventDefault();
            act.run(() => login(token));
          }}
        >
          <h1>Unlock the webhook console</h1>
          <label>
            Session key
            <code>.local/session</code>
            <input
              type="password"
              autoComplete="off"
              required
              value={token}
              onChange={(e) => setToken(e.target.value.trim())}
            />
          </label>
          <button className="primary" disabled={act.busy}>
            <span>Unlock</span>
            <ChevronsRight aria-hidden="true" />
          </button>
        </form>
        {act.feedback}
      </main>
    );
  if (auth.data !== 200)
    return (
      <p role="status">
        {auth.isPending ? "Connecting…" : "Service unavailable. Retrying…"}
      </p>
    );
  return <>{children}</>;
}
export function mountProduct(view: ReactNode, isPublic = false) {
  createRoot(document.getElementById("root")!).render(
    <QueryClientProvider client={cache}>
      {isPublic ? view : <Session>{view}</Session>}
    </QueryClientProvider>,
  );
}
