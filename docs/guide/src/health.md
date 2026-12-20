# Watch health and metrics

The server reports how it is doing in three ways, so you can check it from a load balancer, the console or a monitoring system. The console's Health page shows the last two.

| Route | Who may ask | What it answers |
|---|---|---|
| `GET /v1/health` | Anyone | `{"ok": true}` while the server answers, which makes it the address for a load balancer's or Kubernetes' probe |
| `GET /v1/health/parts` | Any key, or a person's session | Each part and whether it is `ok`, `down` or `not set up`, with a detail |
| `GET /v1/metrics` | Anyone | Counters since the server started, in Prometheus' text format |

## Check each part

| Part | Its name in the answer | What it is |
|---|---|---|
| Database | `database` | Postgres, which holds the project |
| Key broker | `broker` | `fella-broker`, which holds the keys to outside services. The server only asks whether it answers, and never asks it for a key |
| Scheduler | `agent-shift` | What wakes agents: runs asked for, schedules, timers and signals |
| Notifications | `agent-herald` | What tells people |
| Runs | `run-worker` | What starts and follows runs |
| Events out | `event-webhook` | What delivers the audit events to your application's address |
| Escalation check | `escalation-check` | What steps stuck work through its policy |

`not set up` means the server was started without that part, or that a worker has not run yet. The detail says which.

## Read the counters

| Counter | What it counts |
|---|---|
| `fella_requests_total` | Requests answered |
| `fella_refused_total` | Requests answered with a 4xx status |
| `fella_failed_total` | Requests answered with a 5xx status |
| `fella_replayed_total` | Requests answered again from an idempotency key |
| `fella_runs_requested_total` | Runs asked for |
| `fella_runs_blocked_total` | Runs that pre-flight kept from starting |

The counters start from 0 when the server starts. A scraper such as Prometheus keeps their history, and a tool such as Grafana can draw it.

## Scrape the counters with Prometheus

```yaml
scrape_configs:
  - job_name: fella-server
    metrics_path: /v1/metrics
    static_configs:
      - targets: ["fella-server:7080"]
```

When `fella_failed_total` rises, the server's log says what failed. Each counter restarts from 0 with the server, and Prometheus' `rate()` allows for that.

## Next steps

- See runs, costs and decisions over time on the console's [Overview](console.md#what-each-page-shows).
- Keep a copy of your data with [Back up and update](updating.md).
