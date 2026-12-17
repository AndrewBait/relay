import http from "node:http";

import { readFileSync as read } from "node:fs";

import { timingSafeEqual } from "node:crypto";
import { extname } from "node:path";

const product = "relay";
const apiKey = read(".local/key", "utf8").trim();
const session = read(".local/session", "utf8").trim();
if (![apiKey, session].every((value) => /^[a-f0-9]{64}$/.test(value)))
  throw Error("Missing credentials");
const types = {
  ".pdf": "application/pdf",
  ".js": "text/javascript",
  ".html": "text/html",
  ".css": "text/css",
  ".woff2": "font/woff2",
  ".woff": "font/woff",
  ".svg": "image/svg+xml",
};
function handle(req, res) {
  const proto = req.socket.encrypted ? "https" : "http";
  const port = req.socket.localPort;
  const host = "127.0.0.1:" + port;
  const origin = proto + "://" + host;
  const cookieName = "relay-local";
  res.setHeader("Referrer-Policy", "no-referrer");
  res.setHeader("X-Content-Type-Options", "nosniff");
  res.setHeader("Cache-Control", "no-store");
  res.setHeader(
    "Content-Security-Policy",
    "default-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'self'; object-src 'none'; style-src 'self' 'unsafe-inline'; img-src 'self' data:",
  );
  const reject = (code = 403) => {
    res.writeHead(code);
    res.end();
  };
  if (
    req.headers.host !== host ||
    (req.headers.origin && req.headers.origin !== origin)
  )
    return reject();
  const path = req.url.split("?")[0];
  if (req.headers["sec-fetch-site"] === "cross-site" && req.method !== "GET")
    return reject();
  if (
    path === "/session" &&
    req.method === "POST" &&
    req.headers.origin === origin
  ) {
    const secret = Buffer.from(req.headers["x-local-session"] || "");
    if (secret.length !== 64 || !timingSafeEqual(secret, Buffer.from(session)))
      return reject();
    res.setHeader(
      "Set-Cookie",
      cookieName +
        "=" +
        session +
        "; HttpOnly; SameSite=Strict; Path=/" +
        product +
        "/",
    );
    return reject(204);
  }
  const match = path.match(
    /^\/(relay)\/(v1\/[a-zA-Z0-9_/-]+|metrics|health\/ready|openapi\.json|status\/demo)$/,
  );
  if (match) {
    const [, app, route] = match;

    const pub =
      ["openapi.json", "status/demo"].includes(route) && req.method === "GET";
    if (
      !pub &&
      !req.headers.cookie?.split("; ").includes(cookieName + "=" + session)
    )
      return reject(401);
    if (
      req.method === "POST" &&
      req.headers["content-type"] &&
      !req.headers["content-type"].startsWith("application/json")
    )
      return reject(415);
    if (
      req.method !== "GET" &&
      (req.headers.origin !== origin ||
        !["POST", "DELETE"].includes(req.method))
    )
      return reject();
    const headers = pub ? {} : { authorization: "Bearer " + apiKey };
    if (req.headers["idempotency-key"])
      headers["idempotency-key"] = req.headers["idempotency-key"];
    if (req.headers["content-type"])
      headers["content-type"] = "application/json";
    const upstream = http.request(
      {
        hostname: "127.0.0.1",
        port: 8131,
        method: req.method,
        path: req.url.slice(app.length + 1),
        headers,
      },
      (r) => {
        res.writeHead(r.statusCode, {
          "Content-Type": r.headers["content-type"] || "application/json",
        });
        r.on("error", () => res.destroy()).pipe(res);
      },
    );
    upstream.on("error", () => (res.headersSent ? res.destroy() : reject(502)));
    res.on("close", () => upstream.destroy());
    req.pipe(upstream);
    return;
  }
  if (req.method !== "GET") return reject(405);
  let file;
  if (path === "/") {
    res.writeHead(302, { Location: "/" + product + "/" });
    res.end();
    return;
  }
  if (path === "/" + product + "/") file = "dist/index.html";
  if (/^\/assets\/[a-zA-Z0-9_.-]+$/.test(path)) file = "dist" + path;
  if (path === "/" + product + "/docs") file = "web/docs.html";
  if (path === "/docs.js") file = "web/docs.js";
  if (["/swagger-ui-bundle.js", "/swagger-ui.css"].includes(path))
    file = "node_modules/swagger-ui-dist" + path;
  if (!file) return reject(404);
  try {
    const data = read(file);
    res.setHeader(
      "Content-Type",
      types[extname(file)] || "application/octet-stream",
    );
    res.end(data);
  } catch {
    return reject(404);
  }
}
http.createServer(handle).listen(8331, "127.0.0.1");
