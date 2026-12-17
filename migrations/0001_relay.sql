CREATE TABLE endpoints (
 id uuid PRIMARY KEY,
 tenant text NOT NULL,
 name text NOT NULL,
 url text NOT NULL,
 key_version integer NOT NULL DEFAULT 1,
 UNIQUE (tenant,id)
);
CREATE TABLE events (
 tenant text NOT NULL,
 event_id text NOT NULL,
 event_type text NOT NULL,
 endpoint_id uuid NOT NULL,
 idempotency_key text NOT NULL,
 digest bytea NOT NULL,
 original_id uuid NOT NULL,
 body bytea NOT NULL,
 PRIMARY KEY(tenant,event_id),
 UNIQUE(tenant,idempotency_key),
 FOREIGN KEY (tenant,endpoint_id) REFERENCES endpoints(tenant,id)
);
CREATE TABLE deliveries (
 id uuid PRIMARY KEY,
 tenant text NOT NULL,
 event_id text NOT NULL,
 replay_of uuid REFERENCES deliveries(id),
 status text NOT NULL DEFAULT 'pending' CHECK(status IN ('pending','in_flight','retry_wait','delivered','dead_letter')),
 attempt_count integer NOT NULL DEFAULT 0 CHECK(attempt_count BETWEEN 0 AND 5),
 created_at timestamptz NOT NULL DEFAULT now(),
 next_attempt_at timestamptz DEFAULT now(),
 finished_at timestamptz,
 lease_token uuid,
 last_error text,
 FOREIGN KEY (tenant,event_id) REFERENCES events(tenant,event_id),
 CHECK((status='in_flight')=(lease_token IS NOT NULL))
);
CREATE INDEX due_idx ON deliveries(next_attempt_at) WHERE next_attempt_at IS NOT NULL;
CREATE INDEX tenant_history ON deliveries(tenant, created_at DESC);
CREATE TABLE attempts (
 delivery_id uuid NOT NULL REFERENCES deliveries(id),
 attempt_no integer NOT NULL,
 created_at timestamptz NOT NULL DEFAULT now(),
 response_code integer,
 error text,
 duration_ms bigint,
 PRIMARY KEY(delivery_id,attempt_no)
);
CREATE TABLE receiver_modes (
 tenant text PRIMARY KEY,
 mode text NOT NULL DEFAULT 'flaky' CHECK(mode IN ('flaky','healthy','down'))
);
CREATE TABLE receiver_state (
 tenant text NOT NULL,
 event_id text NOT NULL,
 calls integer NOT NULL DEFAULT 1,
 received_at timestamptz,
 PRIMARY KEY (tenant,event_id)
);
CREATE TABLE quotas (
 tenant text PRIMARY KEY,
 bucket timestamptz NOT NULL,
 count integer NOT NULL
);
