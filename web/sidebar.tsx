import { useState, useEffect } from "react";
import {
  ArrowDownToLine,
  ArrowLeft,
  ArrowUpRight,
  BookOpen,
  Braces,
  Fingerprint,
  ListTree,
  Radio,
  ScrollText,
  SquareTerminal,
  Webhook,
} from "lucide-react";

export function Rail() {
  const [active, setActive] = useState("dispatch");
  useEffect(() => {
    const sync = () => {
      const visible = ["dispatch", "events", "endpoints"].filter(
        (id) =>
          (document.getElementById(id)?.getBoundingClientRect().top ?? 1000) <
          120,
      );
      setActive(
        window.innerHeight + window.scrollY >=
          document.documentElement.scrollHeight - 3
          ? "endpoints"
          : (visible.at(-1) ?? "dispatch"),
      );
    };
    sync();
    window.addEventListener("scroll", sync, { passive: true });
    return () => window.removeEventListener("scroll", sync);
  }, []);
  return (
    <aside className="rail">
      <a className="wordmark" href="/relay/" aria-label="Relay home">
        <RelayMark />
        Relay
      </a>
      <div className="rail-label">Workspace</div>
      <nav aria-label="Relay">
        <a
          href="#dispatch"
          aria-current={active === "dispatch" ? "location" : undefined}
        >
          <SquareTerminal />
          Console
        </a>
        <a
          href="#events"
          aria-current={active === "events" ? "location" : undefined}
        >
          <ScrollText />
          Deliveries
        </a>
        <a
          href="#endpoints"
          aria-current={active === "endpoints" ? "location" : undefined}
        >
          <Webhook />
          Endpoints
        </a>
      </nav>
      <div className="rail-label">Resources</div>
      <div className="resources">
        <a href="/relay/docs" target="_blank" rel="noreferrer">
          <BookOpen />
          API docs
          <ArrowUpRight />
        </a>
        <a href="/relay/metrics" target="_blank" rel="noreferrer">
          <Radio />
          Metrics
          <ArrowUpRight />
        </a>
      </div>
      {import.meta.env.MODE !== "standalone" && (
        <a className="back" href="/#projects">
          <ArrowLeft />
          Portfolio
        </a>
      )}
    </aside>
  );
}

export function Signal({ mode }: { mode?: string }) {
  const down = mode === "down";
  return (
    <div aria-hidden="true" className={"signal " + (down ? "offline" : "")}>
      <div>
        <Braces />
        <span>API</span>
      </div>
      <i />
      <div>
        <ListTree />
        <span>Queue</span>
      </div>
      <i />
      <div>
        <Fingerprint />
        <span>Sign</span>
      </div>
      <i />
      <div>
        <ArrowDownToLine />
        <span>Receive</span>
      </div>
    </div>
  );
}

export function RelayMark() {
  return (
    <svg
      width="34"
      height="34"
      viewBox="0 0 36 36"
      fill="none"
      aria-hidden="true"
    >
      <path d="M2 9h16l8 9-8 9H2l8-9z" fill="#ff783e" />
      <path d="M20 6h6l10 12-10 12h-6l10-12z" fill="#ffae73" />
    </svg>
  );
}
