<p align="center">
  <img src="docs/assets/logo-tile.svg" width="80" height="80" alt="AgentFellows">
</p>

<h1 align="center">AgentFellows</h1>

<p align="center">
  <b>Das Open-Source-Backend für KI-Agenten.</b><br>
  Nutze die Agent-Harness deiner Wahl, mit isolierter Ausführung, dauerhaftem Zustand, Gedächtnis und Governance über eine einzige API. Auf deiner eigenen Infrastruktur.<br>
  Open Source · Apache 2.0 · Selbst gehostet
</p>

<p align="center">
  <a href="https://github.com/agentfellows/agentfellows/releases/latest"><img src="https://img.shields.io/github/v/release/agentfellows/agentfellows?color=22698F&labelColor=111111" alt="Release"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-Apache%202.0-666666?labelColor=111111" alt="License: Apache 2.0"></a>
  <a href="https://github.com/agentfellows/agentfellows/actions/workflows/control-plane.yml"><img src="https://github.com/agentfellows/agentfellows/actions/workflows/control-plane.yml/badge.svg" alt="Server tests"></a>
  <a href="https://github.com/agentfellows/agentfellows/actions/workflows/sdk.yml"><img src="https://github.com/agentfellows/agentfellows/actions/workflows/sdk.yml/badge.svg" alt="SDK tests"></a>
  <a href="https://agentfellows.dev"><img src="https://img.shields.io/badge/docs-agentfellows.dev-22698F?labelColor=111111" alt="Docs"></a>
</p>

<p align="center">
  <a href="README.md">English</a> ·
  <b>Deutsch</b> ·
  <a href="README.fr.md">Français</a> ·
  <a href="README.zh-CN.md">简体中文</a>
</p>

---

Diese Übersetzung folgt der [englischen README](README.md). Bei Unterschieden gilt die englische Fassung.

AgentFellows ist ein Open-Source-Backend für Anwendungen, die KI-Agenten ausführen. Deine Anwendung startet Läufe über eine API. AgentFellows führt jeden Agenten in seiner Harness in einer Sandbox aus, speichert Zustand und Gedächtnis und setzt Freigaben, Budgets und ein Audit-Log durch.

![So läuft ein Agent: Deine App ruft das SDK auf, der Server führt die Harness des Agenten in einer Sandbox ohne Schlüssel aus, und der Broker fügt den Schlüssel des Modells auf dem Weg nach draußen hinzu](docs/assets/how-it-runs.png)

- **Native Harness.** Agenten laufen in OpenCode, pi, Kodelet oder goose, mit den eigenen Tools und Skills der Harness. Claude Code funktioniert auch, wenn du es selbst installierst.
- **Jedes Modell.** Die Modelle von Anthropic, jede kompatible API, offene Modelle über Ollama und Apples On-Device-Modelle auf dem Mac.
- **Sandboxes ohne Schlüssel.** Kein echter Schlüssel gelangt je in eine Sandbox. Das Gateway fügt Schlüssel erst auf dem Weg nach draußen hinzu.
- **Freigaben mit Passkey.** Ein Aufruf, der eine Freigabe braucht, wartet, bis ein Mensch ihn mit einem Passkey signiert.
- **Überprüfbares Audit-Log.** Jede Änderung wird in einer Hash-Kette festgehalten, die jeder überprüfen kann.
- **Läuft überall.** Auf deinem Laptop, deinen Servern oder Kubernetes, oder auf einem Server in deinem eigenen Cloud-Konto.

## Installation

```sh
curl -fsSL https://raw.githubusercontent.com/agentfellows/agentfellows/main/install.sh | sh
```

Das Skript prüft die Prüfsumme des Pakets und installiert dann `fella` und die Programme, die es ausführt, in `~/.local/bin`. Es funktioniert auf einem Mac mit Apple-Chip und unter Linux, x86-64 oder arm64.

Oder mit Homebrew:

```sh
brew install agentfellows/tap/fella
```

Pakete für jede Plattform findest du auch auf der [Release-Seite](https://github.com/agentfellows/agentfellows/releases/latest).

## Ausprobieren: Stell deinem ersten Agenten eine Frage

Du brauchst einen API-Schlüssel eines Modellanbieters, zum Beispiel Anthropic, und ein laufendes Docker, wenn du Coding-Agenten nutzen möchtest. Ohne Docker bietet `fella init` an, das System ohne Docker zu betreiben. Wie du stattdessen ein Modell auf deinem eigenen Rechner verwendest, zeigt [Another model](https://agentfellows.dev/docs/quickstart#another-model).

**1. Ein System anlegen.** `fella init` führt dich hindurch: ein Ordner, dein API-Schlüssel, der gleich beim Anbieter geprüft wird, dann startet das System und die Konsole öffnet sich in deinem Browser. Beim ersten Mal startet das Installationsskript oben diesen Schritt für dich.

```sh
fella init
```

Der Ordner enthält:

| Datei&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp; | Was es ist |
|---|---|
| `fella.toml` | Das System: jeder Prozess, die Startreihenfolge und woran `fella` erkennt, dass er bereit ist. |
| `app.env` | Was deine Anwendung braucht: die Adresse des Servers, `FELLA_URL`, und die Datei mit ihrem Schlüssel, `FELLA_KEY_FILE`. |
| `env/` | Die Einstellungen und Passwörter jedes Prozesses. |
| `compose.yaml` | Die Datenbank, die in Docker läuft. Ein System ohne Docker hat diese Datei nicht. |

Hier ist `fella.toml` in gekürzter Form. `fella init` schreibt den vollständigen Pfad jedes Programms hinein.

```toml
name = "my-desk"

[env]
FELLA_LISTEN = "127.0.0.1:7081"
FELLA_ORIGIN = "http://localhost:7081"

[[process]]
name = "postgres"
run = ["docker", "compose", "up"]
ready = "tcp://127.0.0.1:5441"

# The only program that reads keys to outside services.
[[process]]
name = "broker"
run = ["fella-broker", "serve"]
env_files = ["env/broker"]
after = ["migrate"]

# Runs the agents, on the model at the upstream address.
[[process]]
name = "agent-workspace"
run = ["aw", "serve", "--addr", "127.0.0.1:7181", "--upstream", "https://api.anthropic.com"]
ready = "http://127.0.0.1:7181/v1/health"

[[process]]
name = "server"
run = ["fella-server", "serve"]
env_files = ["env/server"]
after = ["project", "broker", "agent-workspace"]
ready = "http://127.0.0.1:7081/v1/health"
```

**2. Starten und beenden.** Auf dem Mac läuft das System im Hintergrund, und `fella down` beendet es. Unter Linux läuft es in diesem Terminal bis Strg-C, und so startest du es wieder:

```sh
cd my-desk
fella up --foreground
```

**3. Einen Agenten fragen.** Lade in einem zweiten Terminal das Beispiel [`hello`](examples/hello/) herunter und führe es mit dem Python-SDK von PyPI aus:

```sh
curl -fsSLO https://raw.githubusercontent.com/agentfellows/agentfellows/main/examples/hello/hello.py
uv run --env-file my-desk/app.env --with agentfellows hello.py "What is a message queue?"
```

Im Kern fordert das Beispiel einen Lauf an und liest die Antwort aus:

```python
import os, time
from pathlib import Path
from agentfellows import Client

fella = Client(
    base_url=os.environ["FELLA_URL"],
    key=Path(os.environ["FELLA_KEY_FILE"]).read_text().strip(),
)
run = fella.request_run(agent_id=agent_id, task="What is a message queue?")
while run["status"] != "ended":
    time.sleep(0.5)
    run = fella.get_run(run["id"])
print(run["answer"])
```

`agent_id` ist der Agent, den das Beispiel beim ersten Start anlegt. [`hello.ts`](examples/hello/hello.ts) macht dasselbe in TypeScript, und der [Quickstart](https://agentfellows.dev/docs/quickstart) behandelt beide.

## Mit einem Coding-Agenten entwickeln

Claude Code kann deine Agenten-App für dich schreiben. Installiere das Plugin `agentfellows` in Claude Code und fordere dann mit `/agentfellows:new-app` eine App an:

```
/plugin install agentfellows --marketplace agentfellows/agentfellows
```

Es stellt ein paar Fragen mit Auswahlmöglichkeiten, baut dann die App, führt sie einmal wirklich aus und prüft ihre Seite. Mehr dazu steht unter [Build with a coding agent](https://agentfellows.dev/docs/coding-agents.html).

## Dokumentation

Die Dokumentation findest du auf Englisch unter **[agentfellows.dev/docs](https://agentfellows.dev/docs/introduction)**:

- **[Quickstart](https://agentfellows.dev/docs/quickstart):** ein erster Agent, mit einem lokalen Modell oder einem API-Anbieter.
- **[Konzepte](https://agentfellows.dev/docs/concepts):** Projekte, Agenten, Läufe, Freigaben und alles Weitere.
- **[Anleitungen](https://agentfellows.dev/docs/agents):** jede Funktion, von dauerhaften Läufen und Budgets bis zu Gedächtnis und Tools.
- **[Betrieb](https://agentfellows.dev/docs/running):** auf einem Rechner, auf einem Server oder auf Kubernetes.
- **[Sicherheit](https://agentfellows.dev/docs/security):** was AgentFellows schützt und worum du dich selbst kümmern musst.
- **[API-Referenz](https://agentfellows.dev/docs/api):** jede Operation von `/v1`.

Dieselben Seiten liegen in [`docs/guide/`](docs/guide/src/SUMMARY.md). So kannst du sie offline lesen oder zusammen mit dem Code ändern.

| SDK | Paket | Installation |
|---|---|---|
| TypeScript | [`@agentfellows/sdk`](sdk/) | `npm install @agentfellows/sdk` |
| Python | [`agentfellows`](sdk-python/) | `pip install agentfellows` |
| Rust | [`agentfellows-client`](control-plane/client/) | aus diesem Repository |
| Jeder HTTP-Client | [`openapi.json`](control-plane/server/openapi.json) | |

## Komponenten

AgentFellows ist ein Server, der aus Komponenten besteht. Jede ist ein Ordner in diesem Repository mit eigener README, und jede funktioniert auch für sich allein.

| Ordner&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp; | Was es macht |
|---|---|
| [`control-plane/`](control-plane/) | **Der Server und seine API,** `/v1`, mit eingebauter Konsole. Führt Agenten aus und verwaltet Freigaben, Budgets und das Audit-Log. |
| [`fella/`](fella/) | **Die Kommandozeile.** Startet alle Prozesse auf deinem Rechner, hält sie am Laufen und aktualisiert sie. |
| [`coffer/`](coffer/) | **Broker für Zugangsdaten.** Schlüssel bleiben in deinem Schlüsselspeicher. Ein Agent erhält eine einmalige Berechtigung für ein Tool, die außerhalb der Sandbox eingelöst wird. |
| [`guard/`](guard/) | **Leitplanken.** Bestimme, was Agenten ausführen dürfen: Jeder Tool-Aufruf wird vor der Ausführung anhand deiner Regeln geprüft. |
| [`shift/`](shift/) | **Dauerhafte Läufe.** Webhooks, Zeitpläne und Timer starten Läufe, die Neustarts überstehen. |
| [`lore/`](lore/) | **Gedächtnis.** Was sich ein Agent zwischen Läufen merkt und wie weit man dem vertrauen kann. |
| [`armory/`](armory/) | **Verbindungen.** Dienste wie GitHub, Slack und Linear, jeder als Daten beschrieben. |
| [`fs/`](fs/) | **Dateien.** Datei-Tools für Agenten, für einen Ordner oder einen Bucket. |
| [`herald/`](herald/) | **Benachrichtigungen** an die Menschen, für die Agenten arbeiten. |
| [`post/`](post/) | **Räume und Briefings.** Menschen und Agenten sprechen in Räumen miteinander, und ein leitender Agent bearbeitet mit seinem Team gemeinsam eine Anfrage. |
| [`sdk/`](sdk/) | **Das TypeScript-SDK,** `@agentfellows/sdk` auf npm. |
| [`sdk-python/`](sdk-python/) | **Das Python-SDK,** `agentfellows` auf PyPI. |
| [`examples/`](examples/) | Anwendungen, die auf den SDKs aufbauen. |

[Agent Workspace](https://github.com/agentfellows/agent-workspace) führt die Sandboxes aus und hat ein eigenes Repository.

## Mitwirken

Beiträge sind willkommen. Jeder Ordner ist ein Produkt mit eigener README, die ein guter Einstieg ist. [CONTRIBUTING.md](CONTRIBUTING.md) erklärt, wie du baust, testest und eine Änderung einreichst und wie du die [CLA](CLA.md) mit einem Kommentar unterschreibst. [GOVERNANCE.md](GOVERNANCE.md) erklärt, wie das Projekt geführt wird, und der [Verhaltenskodex](CODE_OF_CONDUCT.md) gilt für alle, die mitmachen. Wenn du ein Sicherheitsproblem findest, melde es bitte vertraulich. Wie das geht, steht in [SECURITY.md](SECURITY.md).

## Lizenz

Apache 2.0. Einzelheiten stehen in [LICENSING.md](LICENSING.md). Wie du den Namen und das Logo von AgentFellows verwenden darfst, steht in [TRADEMARK.md](TRADEMARK.md).
