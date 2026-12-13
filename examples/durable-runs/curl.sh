#!/usr/bin/env bash
# Durable runs with curl: the same calls as the TypeScript example, for
# the writer it set up. Run it after `pnpm start` has made the writer:
#
#   FELLA_KEY=$(cat ~/.config/durable-runs/key) WRITER=<id> ./curl.sh
#
# The regions marked #region are the samples on the documentation site.
set -euo pipefail

: "${FELLA_URL:=http://127.0.0.1:7080}"
: "${FELLA_KEY:?set FELLA_KEY, the project's API key}"
: "${WRITER:?set WRITER, the writer's id}"
# Fails on an HTTP error, and shows the server's answer.
curl() { command curl -sS --fail-with-body -H "Content-Type: application/json" "$@"; echo; }

# #region wake
# A release was published: wake the writer. The key names the event,
# so the same event sent twice wakes the writer once.
curl -X POST "$FELLA_URL/v1/wakes" \
  -H "Authorization: Bearer $FELLA_KEY" \
  -d '{"agent_id": "'"$WRITER"'",
       "task": "Write a two-line note announcing release v2.6, which adds timers and signals.",
       "key": "release:v2.6:published", "labels": ["release:v2.6"]}'
# {"woken":true}
# #endregion wake

# #region timer
# Check back in 30 seconds. Setting the same key again moves the timer.
AT=$(date -u -v+30S +%Y-%m-%dT%H:%M:%SZ 2>/dev/null || date -u -d '+30 seconds' +%Y-%m-%dT%H:%M:%SZ)
curl -X PUT "$FELLA_URL/v1/timers/release:v2.6:reminder" \
  -H "Authorization: Bearer $FELLA_KEY" \
  -d '{"agent_id": "'"$WRITER"'", "at": "'"$AT"'",
       "task": "Write a one-line reminder for the team to share the v2.6 note."}'
# #endregion timer

# #region wait
# Publish once the deploy is done; if it takes more than a day, say so.
curl -X PUT "$FELLA_URL/v1/waits/deploy:v2.6:done" \
  -H "Authorization: Bearer $FELLA_KEY" \
  -d '{"agent_id": "'"$WRITER"'",
       "task": "The v2.6 deploy finished: write a one-line changelog entry for it.",
       "timeout_seconds": 86400,
       "timeout_task": "The v2.6 deploy has not finished after a day: tell the team."}'
# #endregion wait

# #region signal
# The deploy pipeline gets a key that can send signals and nothing else.
PIPELINE_KEY=$(curl -X POST "$FELLA_URL/v1/keys" \
  -H "Authorization: Bearer $FELLA_KEY" \
  -d '{"name": "deploy pipeline, curl, '"$(date +%s)"'", "scopes": ["signals:send"]}' |
  sed -E 's/.*"secret":"([^"]+)".*/\1/')

# ...and, when the deploy is done:
curl -X POST "$FELLA_URL/v1/signals/deploy:v2.6:done" \
  -H "Authorization: Bearer $PIPELINE_KEY" \
  -d '{"data": {"version": "v2.6", "environment": "production"}}'
# {"delivered":true}
# #endregion signal

# #region schedule
# Every weekday at 08:00, London time.
curl -X PUT "$FELLA_URL/v1/schedules/morning-digest" \
  -H "Authorization: Bearer $FELLA_KEY" \
  -d '{"agent_id": "'"$WRITER"'", "cron": "0 8 * * 1-5",
       "time_zone": "Europe/London",
       "task": "Write the morning digest of yesterday'"'"'s releases."}'
# #endregion schedule

# #region follow
curl "$FELLA_URL/v1/shifts?agent_id=$WRITER&limit=10" \
  -H "Authorization: Bearer $FELLA_KEY"
# #endregion follow
