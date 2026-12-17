const base = location.origin + "/" + location.pathname.split("/")[1];
fetch(base + "/openapi.json")
  .then((r) => r.json())
  .then((spec) => {
    spec.servers = [{ url: base }];
    SwaggerUIBundle({
      dom_id: "#swagger",
      spec,
      validatorUrl: null,
      requestInterceptor: (r) => {
        if (r.method === "POST")
          r.headers["Idempotency-Key"] ??= crypto.randomUUID();
        return r;
      },
    });
  });
