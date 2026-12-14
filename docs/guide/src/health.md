# Health and metrics

The server answers three ways for how it stands. The console's Health page shows the last two.

| Route | Who may ask | What it answers |
|---|---|---|
| `GET /v1/health` | Anyone | `{"ok": true}` while the server answers: the address for a load balancer's or Kubernetes' probe |
| `GET /v1/health/parts` | Any key, or a person's session | Each part and whether it is `ok`, `down` or `not set up`, with a detail |
| `GET /v1/metrics` | Anyone | Counters since the server started, in Prometheus' text format |

## The parts

| Part | Its name in the answer | What it is |
|---|---|---|
| Database | `database` | Postgres, which holds the project |
| Key broker | `broker` | `fella-broker`, which holds the keys to outside services. It is asked whether it answers, never for a key |
| Scheduler | `agent-shift` | What wakes agents: runs asked for, schedules, timers and signals |
| Notifications | `agent-herald` | What tells people |
| Runs | `run-worker` | What starts and follows runs |
| Events out | `event-webhook` | What delivers the audit events to your application's address |
| Escalation check | `escalation-check` | What steps stuck work through its policy |

`not set up` is a part the server was started without, or a worker that has not run yet; the detail says which.

## The counters

| Counter | What it counts |
|---|---|
| `fella_requests_total` | Requests answered |
| `fella_refused_total` | Requests answered with a 4xx status |
| `fella_failed_total` | Requests answered with a 5xx status |
| `fella_replayed_total` | Requests answered again from an idempotency key |
| `fella_runs_requested_total` | Runs asked for |
| `fella_runs_blocked_total` | Runs pre-flight kept from starting |

They start from 0 when the server starts. Their history is kept by whatever scrapes them, such as Prometheus, and drawn by a tool such as Grafana.

## Scraping with Prometheus

```yaml
scrape_configs:
  - job_name: fella-server
    metrics_path: /v1/metrics
    static_configs:
      - targets: ["fella-server:7080"]
```

When `fella_failed_total` rises, the server's log says what failed. Each counter restarts from 0 with the server, which Prometheus' `rate()` allows for.
