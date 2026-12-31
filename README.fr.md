<p align="center">
  <img src="docs/assets/logo-tile.svg" width="80" height="80" alt="AgentFellows">
</p>

<h1 align="center">AgentFellows</h1>

<p align="center">
  <b>Le backend open source pour les agents IA.</b><br>
  Utilisez le harness d'agent de votre choix, avec une exécution isolée, un état durable, une mémoire et une gouvernance, le tout via une seule API. Sur votre propre infrastructure.<br>
  Open source · Apache 2.0 · Auto-hébergé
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
  <a href="README.de.md">Deutsch</a> ·
  <b>Français</b> ·
  <a href="README.zh-CN.md">简体中文</a>
</p>

---

Cette traduction suit le [README en anglais](README.md). En cas de différence, la version anglaise fait foi.

AgentFellows est un backend open source pour les applications qui font tourner des agents IA. Votre application lance des exécutions via une seule API. AgentFellows fait tourner chaque agent dans son harness, au sein d'un bac à sable (sandbox), conserve son état et sa mémoire, et applique les approbations, les budgets et un journal d'audit.

![Comment un agent s'exécute : votre application appelle le SDK, le serveur fait tourner le harness de l'agent dans un bac à sable sans aucune clé, et le broker ajoute la clé du modèle à la sortie](docs/assets/how-it-runs.png)

- **Harness natif.** Les agents tournent dans OpenCode, pi, Kodelet ou goose, avec les outils et les skills propres au harness. Claude Code fonctionne aussi, si vous l'installez vous-même.
- **Tous les modèles.** Les modèles d'Anthropic, toute API compatible, les modèles ouverts via Ollama et les modèles embarqués d'Apple sur Mac.
- **Bacs à sable sans clés.** Aucune vraie clé n'entre jamais dans un bac à sable. La passerelle ajoute les clés aux appels à la sortie.
- **Approbations par passkey.** Un appel qui nécessite une approbation attend qu'une personne le signe avec une passkey (clé d'accès).
- **Journal d'audit vérifiable.** Chaque modification est enregistrée dans une chaîne de hachage que tout le monde peut vérifier.
- **Partout où vous voulez.** Votre ordinateur portable, vos serveurs ou Kubernetes, ou un serveur dans votre propre compte cloud.

## Installation

```sh
curl -fsSL https://raw.githubusercontent.com/agentfellows/agentfellows/main/install.sh | sh
```

Le script vérifie la somme de contrôle du paquet, puis installe `fella` et les programmes qu'il fait tourner dans `~/.local/bin`. Il fonctionne sur un Mac à puce Apple et sous Linux, x86-64 ou arm64.

Ou avec Homebrew :

```sh
brew install agentfellows/tap/fella
```

Vous trouverez aussi des paquets pour chaque plateforme sur la [page des versions](https://github.com/agentfellows/agentfellows/releases/latest).

## Essayez : posez une question à votre premier agent

Il vous faut une clé d'API d'un fournisseur de modèles, comme Anthropic, et Docker en cours d'exécution si vous voulez des agents de code. Sans Docker, `fella init` vous propose de vous en passer. Pour utiliser plutôt un modèle sur votre propre ordinateur, consultez [Another model](https://agentfellows.dev/docs/quickstart#another-model).

**1. Créez un système.** `fella init` vous guide : un dossier, votre clé d'API, aussitôt essayée auprès du fournisseur, puis il démarre le système et ouvre la console dans votre navigateur. La première fois, le script d'installation ci-dessus le lance pour vous.

```sh
fella init
```

Le dossier contient :

| Fichier&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp; | Son rôle |
|---|---|
| `fella.toml` | Le système : chaque processus, son ordre de démarrage et la façon dont `fella` sait qu'il est prêt. |
| `app.env` | Ce dont votre application a besoin : l'adresse du serveur, `FELLA_URL`, et le fichier qui contient sa clé, `FELLA_KEY_FILE`. |
| `env/` | Les réglages et les mots de passe de chaque processus. |
| `compose.yaml` | La base de données, qui tourne dans Docker. Un système sans Docker n'a pas ce fichier. |

Voici `fella.toml`, en version abrégée. `fella init` y écrit le chemin complet de chaque programme.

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

**2. Démarrez-le et arrêtez-le.** Sur Mac, le système tourne en arrière-plan et `fella down` l'arrête. Sous Linux, il tourne dans ce terminal jusqu'à Ctrl-C, et ceci le redémarre :

```sh
cd my-desk
fella up --foreground
```

**3. Interrogez un agent.** Dans un second terminal, téléchargez l'exemple [`hello`](examples/hello/) et lancez-le avec le SDK Python depuis PyPI :

```sh
curl -fsSLO https://raw.githubusercontent.com/agentfellows/agentfellows/main/examples/hello/hello.py
uv run --env-file my-desk/app.env --with agentfellows hello.py "What is a message queue?"
```

Pour l'essentiel, l'exemple demande une exécution et lit la réponse :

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

`agent_id` est l'agent que l'exemple crée à son premier lancement. [`hello.ts`](examples/hello/hello.ts) fait la même chose en TypeScript, et le [guide de démarrage rapide](https://agentfellows.dev/docs/quickstart) couvre les deux.

## Développez avec un agent de code

Claude Code peut écrire votre application d'agents pour vous. Installez le plugin `agentfellows` dans Claude Code, puis demandez une application avec `/agentfellows:new-app` :

```
/plugin install agentfellows --marketplace agentfellows/agentfellows
```

Il pose quelques questions à choix, puis construit l'application, l'exécute une fois pour de vrai et vérifie sa page. La page [Build with a coding agent](https://agentfellows.dev/docs/coding-agents.html) l'explique en détail.

## Documentation

La documentation, en anglais, se trouve sur **[agentfellows.dev/docs](https://agentfellows.dev/docs/introduction)** :

- **[Démarrage rapide](https://agentfellows.dev/docs/quickstart) :** un premier agent, avec un modèle local ou un fournisseur d'API.
- **[Concepts](https://agentfellows.dev/docs/concepts) :** projets, agents, exécutions, approbations et tout le reste.
- **[Guides](https://agentfellows.dev/docs/agents) :** chaque fonctionnalité, des exécutions durables et des budgets à la mémoire et aux outils.
- **[Mise en service](https://agentfellows.dev/docs/running) :** sur une machine, sur un serveur ou sur Kubernetes.
- **[Sécurité](https://agentfellows.dev/docs/security) :** ce qu'AgentFellows protège, et ce qui reste à votre charge.
- **[Référence de l'API](https://agentfellows.dev/docs/api) :** chaque opération de `/v1`.

Les mêmes pages se trouvent dans [`docs/guide/`](docs/guide/src/SUMMARY.md) : vous pouvez les lire hors ligne ou les modifier en même temps que le code.

| SDK | Paquet | Installation |
|---|---|---|
| TypeScript | [`@agentfellows/sdk`](sdk/) | `npm install @agentfellows/sdk` |
| Python | [`agentfellows`](sdk-python/) | `pip install agentfellows` |
| Rust | [`agentfellows-client`](control-plane/client/) | depuis ce dépôt |
| Tout client HTTP | [`openapi.json`](control-plane/server/openapi.json) | |

## Composants

AgentFellows est un serveur unique, construit à partir de composants. Chacun est un dossier de ce dépôt avec son propre README, et chacun fonctionne aussi seul.

| Dossier&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp; | Son rôle |
|---|---|
| [`control-plane/`](control-plane/) | **Le serveur et son API,** `/v1`, avec la console intégrée. Fait tourner les agents et gère les approbations, les budgets et le journal d'audit. |
| [`fella/`](fella/) | **La ligne de commande.** Démarre tous les processus sur votre machine, les maintient en marche et les met à jour. |
| [`coffer/`](coffer/) | **Broker d'identifiants.** Les clés restent dans votre magasin de clés. Un agent reçoit une autorisation à usage unique pour un seul outil, utilisée hors du bac à sable. |
| [`guard/`](guard/) | **Garde-fous.** Contrôlez ce que les agents peuvent exécuter : chaque appel d'outil est vérifié selon vos règles avant d'être lancé. |
| [`shift/`](shift/) | **Exécutions durables.** Des webhooks, des planifications et des minuteurs lancent des exécutions qui survivent aux redémarrages. |
| [`lore/`](lore/) | **Mémoire.** Ce qu'un agent retient d'une exécution à l'autre, et le degré de confiance à lui accorder. |
| [`armory/`](armory/) | **Connexions.** Des services comme GitHub, Slack et Linear, chacun décrit sous forme de données. |
| [`fs/`](fs/) | **Fichiers.** Des outils de fichiers pour les agents, sur un dossier ou un bucket. |
| [`herald/`](herald/) | **Notifications** aux personnes pour qui les agents travaillent. |
| [`post/`](post/) | **Salons et briefs.** Les personnes et les agents échangent dans des salons, et un agent principal traite une demande avec son équipe. |
| [`sdk/`](sdk/) | **Le SDK TypeScript,** `@agentfellows/sdk` sur npm. |
| [`sdk-python/`](sdk-python/) | **Le SDK Python,** `agentfellows` sur PyPI. |
| [`examples/`](examples/) | Des applications construites avec les SDK. |

[Agent Workspace](https://github.com/agentfellows/agent-workspace) fait tourner les bacs à sable et possède son propre dépôt.

## Contribuer

Les contributions sont les bienvenues. Chaque dossier est un produit avec son propre README, un bon point de départ. [CONTRIBUTING.md](CONTRIBUTING.md) explique comment compiler, tester et proposer une modification, et comment signer le [CLA](CLA.md) avec un simple commentaire. [GOVERNANCE.md](GOVERNANCE.md) explique comment le projet est dirigé, et le [code de conduite](CODE_OF_CONDUCT.md) s'applique à toutes les personnes qui participent. Si vous trouvez un problème de sécurité, merci de le signaler en privé. [SECURITY.md](SECURITY.md) explique comment faire.

## Licence

Apache 2.0. Consultez [LICENSING.md](LICENSING.md) pour les détails, et [TRADEMARK.md](TRADEMARK.md) pour savoir comment utiliser le nom et le logo d'AgentFellows.
