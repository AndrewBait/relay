import http from 'k6/http'
import { check } from 'k6'
import exec from 'k6/execution'

export const options = {
  scenarios: {
    burst: {
      executor: 'shared-iterations',
      vus: 10,
      iterations: 60,
      maxDuration: '20s',
    },
  },
  thresholds: { checks: ['rate==1'], http_req_failed: ['rate==0'] },
  summaryTrendStats: ['med', 'p(95)', 'p(99)', 'max'],
}

export default function () {
  const eventId = 'bench_' + exec.scenario.iterationInTest
  const response = http.post(
    'http://127.0.0.1:' + __ENV.RELAY_PORT + '/v1/events',
    JSON.stringify({
      endpoint_id: '00000000-0000-0000-0000-000000000001',
      event: {
        event_id: eventId,
        type: 'demo.created',
        occurred_at: new Date().toISOString(),
        data: { amount_minor: 20000, currency: 'BRL' },
      },
    }),
    {
      redirects: 0,
      headers: {
        Authorization: 'Bearer ' + __ENV.RELAY_LOAD_KEY,
        'Content-Type': 'application/json',
        'Idempotency-Key': eventId,
      },
    },
  )
  check(response, {
    committed: (r) => r.status === 202 && r.json('event_id') === eventId,
  })
}
