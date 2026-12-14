{{/* The release's name, given to everything the chart makes. */}}
{{- define "af.name" -}}
{{- .Release.Name | trunc 50 | trimSuffix "-" -}}
{{- end -}}

{{- define "af.labels" -}}
app.kubernetes.io/name: agentfellows
app.kubernetes.io/instance: {{ .Release.Name }}
app.kubernetes.io/version: {{ .Chart.AppVersion | quote }}
app.kubernetes.io/managed-by: {{ .Release.Service }}
{{- end -}}

{{- define "af.image" -}}
{{ .Values.image.registry }}/agentfellows:{{ .Values.image.tag | default .Chart.AppVersion }}
{{- end -}}

{{- define "af.awImage" -}}
{{ .Values.image.registry }}/aw:{{ .Values.image.tag | default .Chart.AppVersion }}
{{- end -}}

{{- define "af.judgeImage" -}}
{{ .Values.image.registry }}/fella-judge:{{ .Values.image.tag | default .Chart.AppVersion }}
{{- end -}}

{{/* The Secret that holds the database's passwords. */}}
{{- define "af.dbSecret" -}}
{{- .Values.postgres.existingSecret | default (include "af.name" .) -}}
{{- end -}}

{{- define "af.modelSecret" -}}
{{- .Values.model.existingSecret | default (include "af.name" .) -}}
{{- end -}}

{{- define "af.dbHost" -}}
{{- if .Values.postgres.bundled -}}
{{ include "af.name" . }}-postgres
{{- else -}}
{{ required "postgres.host is needed when postgres.bundled is false" .Values.postgres.host }}
{{- end -}}
{{- end -}}

{{/* Where agent-workspace keeps sessions: the same path in its container and
in the Docker sidecar, which mounts each session's folder by that path. */}}
{{- define "af.awHome" -}}/var/lib/agentfellows/aw{{- end -}}

{{/* What every part of the server is told, as `fella init` writes it. */}}
{{- define "af.fellaEnv" -}}
- { name: FELLA_LISTEN, value: "0.0.0.0:7080" }
# Where people's pages are served: their passkeys belong to it.
- { name: FELLA_ORIGIN, value: {{ required "origin is needed: the address people open" .Values.origin | quote }} }
- { name: FELLA_BROKER_SOCKET, value: /data/broker/broker.sock }
- { name: FELLA_SECRETS_FILE, value: /data/broker/secrets.json }
- { name: FELLA_PLUGINS_DIR, value: /data/plugins }
# The system's key and the broker's folder, which no MCP program may read.
- { name: FELLA_PROGRAMS_NEVER, value: "/data/key:/data/broker" }
- name: FELLA_APP_PASSWORD
  valueFrom:
    secretKeyRef: { name: {{ include "af.dbSecret" . }}, key: app-password }
- name: FELLA_DATABASE_URL
  value: postgres://fella_app:$(FELLA_APP_PASSWORD)@{{ include "af.dbHost" . }}:{{ .Values.postgres.port }}/{{ .Values.postgres.database }}
{{- end -}}
