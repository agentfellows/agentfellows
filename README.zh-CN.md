<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/assets/logo.svg">
    <img src="docs/assets/logo-light.svg" width="64" height="64" alt="AgentFellows">
  </picture>
</p>

<h1 align="center">AgentFellows</h1>

<p align="center">
  <b>面向 AI 智能体的开源后端。</b><br>
  自由选择智能体框架（harness），通过一个 API 获得隔离执行、持久状态、记忆和治理能力。运行在你自己的基础设施上。<br>
  开源 · Apache 2.0 · 自托管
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
  <a href="README.fr.md">Français</a> ·
  <b>简体中文</b>
</p>

---

本文译自[英文 README](README.md)。如有差异，以英文版为准。

AgentFellows 是一个开源后端，服务于运行 AI 智能体的应用。你的应用通过一个 API 启动智能体的运行，AgentFellows 则在沙箱中用相应的 harness 运行每个智能体，保存其状态和记忆，并落实审批、预算和审计日志。

![智能体如何运行：你的应用调用 SDK，服务器在不含任何密钥的沙箱中运行智能体的 harness，broker 在请求发出时加上模型的密钥](docs/assets/how-it-runs.png)

- **原生 harness。** 智能体运行在 OpenCode、pi、Kodelet 或 goose 中，并使用 harness 自带的工具和技能。自行安装后，也可以使用 Claude Code。
- **任意模型。** Anthropic 的模型、任何兼容的 API、通过 Ollama 运行的开放模型，以及 Mac 上的 Apple 端侧模型。
- **沙箱内无密钥。** 真实密钥绝不会进入沙箱。网关只在调用发出时加上密钥。
- **通行密钥审批。** 需要审批的调用会一直等待，直到有人用通行密钥（passkey）签名。
- **可验证的审计日志。** 每次变更都记录在哈希链中，任何人都可以验证。
- **随处运行。** 你的笔记本电脑、你的服务器或 Kubernetes，或者你自己云账户中的服务器。

## 安装

```sh
curl -fsSL https://raw.githubusercontent.com/agentfellows/agentfellows/main/install.sh | sh
```

脚本会先核对安装包的校验和，再把 `fella` 及其运行的程序安装到 `~/.local/bin`。支持搭载 Apple 芯片的 Mac，以及 x86-64 或 arm64 的 Linux。

或者使用 Homebrew：

```sh
brew install agentfellows/tap/fella
```

你也可以在[发布页面](https://github.com/agentfellows/agentfellows/releases/latest)找到各平台的安装包。

## 试一试：向你的第一个智能体提问

你需要正在运行的 Docker，以及一个模型：本地模型或 API 密钥均可。以下步骤使用本地模型，这也是 `fella init` 的默认设置。如果你更想使用 API 密钥，请参阅[快速入门](https://agentfellows.dev/docs/quickstart)。

**1. 创建系统。** 拉取默认模型，然后让 `fella init` 把系统的设置和密钥写入一个文件夹：

```sh
ollama pull qwen2.5:7b
fella init ~/my-desk
```

该文件夹包含：

| 文件&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp; | 说明 |
|---|---|
| `fella.toml` | 系统本身：每个进程、启动顺序，以及 `fella` 如何判断进程已就绪。 |
| `app.env` | 你的应用所需的内容：服务器地址 `FELLA_URL`，以及存放密钥的文件 `FELLA_KEY_FILE`。 |
| `env/` | 每个进程的设置和密码。 |
| `compose.yaml` | 在 Docker 中运行的数据库。 |

下面是精简后的 `fella.toml`。`fella init` 会写入每个程序的完整路径。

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
run = ["aw", "serve", "--addr", "127.0.0.1:7181", "--upstream", "http://127.0.0.1:11434"]
ready = "http://127.0.0.1:7181/v1/health"

[[process]]
name = "server"
run = ["fella-server", "serve"]
env_files = ["env/server"]
after = ["project", "broker", "agent-workspace"]
ready = "http://127.0.0.1:7081/v1/health"
```

**2. 启动系统。** 所有进程按顺序启动，按 Ctrl-C 可全部停止。启动后，控制台位于 http://127.0.0.1:7081 。

```sh
fella up --foreground -c ~/my-desk/fella.toml
```

**3. 向智能体提问。** 在第二个终端中下载 [`hello`](examples/hello/) 示例，并用 PyPI 上的 Python SDK 运行：

```sh
curl -fsSLO https://raw.githubusercontent.com/agentfellows/agentfellows/main/examples/hello/hello.py
uv run --env-file ~/my-desk/app.env --with agentfellows hello.py "What is a message queue?"
```

示例的核心是请求一次运行，然后读取答案：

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

`agent_id` 是示例首次运行时创建的智能体。[`hello.ts`](examples/hello/hello.ts) 用 TypeScript 实现了同样的功能，[快速入门](https://agentfellows.dev/docs/quickstart)对两者都有介绍。

## 使用编程智能体开发

Claude Code 可以替你编写智能体应用。在 Claude Code 中安装 `agentfellows` 插件，然后用 `/agentfellows:new-app` 提出你想要的应用：

```
/plugin install agentfellows --marketplace agentfellows/agentfellows
```

它会提出几个带选项的问题，然后构建应用，实际运行一次并检查页面。详情请参阅 [Build with a coding agent](https://agentfellows.dev/docs/coding-agents.html)。

## 文档

英文文档位于 **[agentfellows.dev/docs](https://agentfellows.dev/docs/introduction)**：

- **[快速入门](https://agentfellows.dev/docs/quickstart)：** 使用本地模型或 API 提供商运行第一个智能体。
- **[概念](https://agentfellows.dev/docs/concepts)：** 项目、智能体、运行、审批等。
- **[指南](https://agentfellows.dev/docs/agents)：** 介绍每项功能，从持久运行和预算到记忆和工具。
- **[部署运行](https://agentfellows.dev/docs/running)：** 在单台机器、服务器或 Kubernetes 上运行。
- **[安全](https://agentfellows.dev/docs/security)：** AgentFellows 保护什么，以及哪些需要你自己负责。
- **[API 参考](https://agentfellows.dev/docs/api)：** `/v1` 的每个操作。

同样的页面也在 [`docs/guide/`](docs/guide/src/SUMMARY.md) 中，你可以离线阅读，也可以随代码一起修改。

| SDK | 软件包 | 安装 |
|---|---|---|
| TypeScript | [`@agentfellows/sdk`](sdk/) | `npm install @agentfellows/sdk` |
| Python | [`agentfellows`](sdk-python/) | `pip install agentfellows` |
| Rust | [`agentfellows-client`](control-plane/client/) | 从本仓库获取 |
| 任意 HTTP 客户端 | [`openapi.json`](control-plane/server/openapi.json) | |

## 组件

AgentFellows 是一个由多个组件构成的服务器。每个组件都是本仓库中的一个文件夹，有自己的 README，也都可以单独使用。

| 文件夹&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp; | 作用 |
|---|---|
| [`control-plane/`](control-plane/) | **服务器及其 API** `/v1`，内置控制台。运行智能体，并管理审批、预算和审计日志。 |
| [`fella/`](fella/) | **命令行工具。** 启动你机器上的所有进程，保持其运行并进行更新。 |
| [`coffer/`](coffer/) | **凭据代理。** 密钥留在你的密钥存储中。智能体获得的是针对单个工具的一次性授权，并在沙箱之外兑现。 |
| [`guard/`](guard/) | **防护规则。** 控制智能体可以执行什么：每次工具调用在运行前都会按你的规则检查。 |
| [`shift/`](shift/) | **持久运行。** 由 Webhook、计划任务和定时器启动的运行，重启后仍可继续。 |
| [`lore/`](lore/) | **记忆。** 智能体在多次运行之间记住的内容，以及这些内容的可信程度。 |
| [`armory/`](armory/) | **连接。** GitHub、Slack 和 Linear 等服务，每个都以数据形式描述。 |
| [`fs/`](fs/) | **文件。** 供智能体使用的文件工具，可操作文件夹或存储桶。 |
| [`herald/`](herald/) | **通知**智能体所服务的人。 |
| [`post/`](post/) | **房间与简报。** 人和智能体在房间中交流，主导智能体与其团队共同完成一项请求。 |
| [`sdk/`](sdk/) | **TypeScript SDK**，即 npm 上的 `@agentfellows/sdk`。 |
| [`sdk-python/`](sdk-python/) | **Python SDK**，即 PyPI 上的 `agentfellows`。 |
| [`examples/`](examples/) | 基于这些 SDK 构建的应用。 |

[Agent Workspace](https://github.com/agentfellows/agent-workspace) 负责运行沙箱，有自己独立的仓库。

## 参与贡献

欢迎贡献。每个文件夹都是一个产品，有自己的 README，很适合作为起点。[CONTRIBUTING.md](CONTRIBUTING.md) 介绍了如何构建、测试和提交更改，以及如何通过一条评论签署 [CLA](CLA.md)。[GOVERNANCE.md](GOVERNANCE.md) 介绍了项目的管理方式，[行为准则](CODE_OF_CONDUCT.md)适用于所有参与者。如果你发现安全问题，请私下报告，具体方法见 [SECURITY.md](SECURITY.md)。

## 许可证

Apache 2.0。详情见 [LICENSING.md](LICENSING.md)；关于如何使用 AgentFellows 的名称和徽标，见 [TRADEMARK.md](TRADEMARK.md)。
