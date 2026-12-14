# RFC 0062: Sandboxes on demand

**Status:** Accepted, 2026-12-11, and built (step 3 in agent-workspace), every question answered as recommended; steps 1 and 2 built on 2026-12-11 and 2026-12-12; step 4 built on 2026-12-12 against a stand-in for Hetzner's API, tried against Hetzner on 2026-12-12; amended on 2026-12-12 with the model relay (section 4b).

## In one paragraph

A system has two halves: the control plane, which is always on (`fella-server`, `fella-broker` and Postgres), and the sandboxes where agents' runs happen, which are needed only while a run goes. Today both sit on one machine, or in one Kubernetes Pod, and that machine is sized for the busiest hour. This RFC lets sandboxes run apart from the server and only when wanted. First, Agent Workspace runs on machines of its own, sandbox hosts, which the server reaches as it reaches any provider profile today. Then several hosts serve one profile, and the server places each run on one with room. Then a sandbox is a small virtual machine of its own (a microVM) rather than a container sharing the host's kernel, with Agent Workspace's Docker interface kept where it can be. Last, a host is started when runs wait and stopped when it has none, so a quiet system runs only its control plane. Every limit stays outside the sandbox: the key, the budget, the clock and the network are held by the gateway and the edge, wherever the sandbox runs.

## Words used here

- **Control plane:** `fella-server`, `fella-broker` and Postgres. It holds the API, the console, the keys and the records, and it is always on.
- **Sandbox:** where one run's agent works, with its workspace; today a container Agent Workspace starts per session.
- **Sandbox host:** a machine running Agent Workspace (`aw serve`), which starts sandboxes for the sessions the server asks for.
- **MicroVM:** a small virtual machine with its own kernel that starts in about a second, such as one run by Firecracker or Cloud Hypervisor.
- **On demand:** a sandbox host started when work waits for one, and stopped when it has none.

## Why

1. **One machine is sized for the busiest hour.** A server that runs ten agents at once at nine in the morning and none at night is paid for as ten all day. The control plane needs little; sandboxes need the memory and the processors.
2. **Containers share the host's kernel.** Agent Workspace's `docker` sandbox gives a run its own filesystem and network, and the host's kernel. An agent runs code it wrote or read, and a flaw in the kernel is a way out of every container. Agent Workspace's `apple` sandbox is already a small virtual machine, on a Mac; Linux has no such kind in it yet.
3. **Kubernetes needs a privileged Pod.** The Helm chart runs sandboxes in a Docker inside the Pod (`deploy/helm/agentfellows`, `sandbox.dindImage`), which must be privileged. Many managed clusters refuse privileged Pods, and a privileged Pod is a way to the node.
4. **One machine is one place to fail.** A server whose sandboxes fill its memory slows its API and console with them; `FELLA_MIN_FREE_MEMORY` holds runs back to protect it.

What exists already makes the first step small:

- **The server reaches Agent Workspace by address.** A provider profile names an Agent Workspace (`service_url`) and the variable holding its key (`key_env`); `FELLA_SERVICES` lists which addresses may get which key. A tier maps to a profile. Two profiles at two addresses send runs to two places today.
- **A session needs no shared disk with the server.** A run's uploads, skills and inputs are fetched by its session from the server's address before the sandbox starts (`/v1/runs/{id}/inputs/{n}`, `/v1/runs/{id}/skills/{n}`); its tools are called at the server's gateway; its events and output are read from Agent Workspace's API and copied into the ledger.

## How others do it

- **Hosted sandbox services** start a Firecracker microVM per session, in under a second from a snapshot, and stop it when the session ends; a customer pays for the seconds used.
- **Kubernetes** runs a Pod in a microVM with Kata Containers, or under gVisor's kernel in user space, chosen per Pod with a RuntimeClass. Nothing else about the Pod changes.
- **Docker** runs a container through Kata (the `kata` runtime) or gVisor (`runsc`) with `--runtime`, keeping the commands and images it has.
- **Function platforms** run each call in a microVM too, and cap a call's length; AWS Lambda's is 15 minutes, shorter than many agents' runs.
- **CI services** start a runner machine per job and stop it after, scaling to none overnight; a job waits for a machine when none is warm.

A microVM per run, started on demand from a pool kept warm, and the control plane apart from it, are common to them.

## The design

### 1. Sandbox hosts apart from the server

A sandbox host is a machine running `aw serve` and nothing of the control plane. The server reaches it through a provider profile, as today.

- **The server's address, reachable from the host.** A session calls back to the server: its gateway, inputs and skills. `FELLA_TOOLS_URL` already names the gateway's address sandboxes use, `http://FELLA_LISTEN/v1/tools` by default, and the inputs and skills addresses follow it. A host on another machine needs it set to an `https://` address that host reaches. The guide's settings page gains it, which it lacks today.
- **Traffic between them is encrypted.** The server to the host over `https://`, with the host's key in `FELLA_SERVICES`; the host's sessions to the server over `https://`, each with its run's own token, as now.
- **A guide page, "Sandbox hosts":** one control plane and one or more hosts with Docker Compose, the addresses each needs, and the firewall: the host takes requests from the server alone, and reaches the server, the model provider and the hosts agents may reach.
- **The Helm chart** gains hosts as a Deployment of their own, apart from the server's Pod.

### 2. Several hosts for one profile

A profile names one or more hosts. The server places each run on the one with the most free places, as `limits` counts them today for the whole server, and keeps which host a run is on with the run, so its events, output and stop go to the same host.

- **A host's health:** each host answers whether it is well and how many places it has free; a host that does not answer gets no new runs, and its runs are marked `lost` after a time, as a run whose session was lost is today.
- **Shown in the console:** the Health page of RFC 0061 lists each host, its runs and its free places.

### 3. MicroVM sandboxes

A sandbox kind in Agent Workspace that runs each session in its own microVM on Linux. Agent Workspace is its own product, so the kind is designed in its own RFC; this one asks for these properties:

- **Its own kernel** for each session, as `apple` gives on a Mac.
- **The same edge:** the sandbox's network reaches its edge and nothing else, and the key never enters it.
- **Docker kept where it can be:** Kata or gVisor as Docker's runtime, so images, the edge and the session's commands are unchanged; Firecracker called directly only if starting time needs it.
- **On Kubernetes, a Pod per session** with a RuntimeClass of Kata or gVisor, which removes the privileged Docker in the server's Pod.
- **Needs hardware virtualisation (KVM).** A bare-metal machine has it; a cloud's virtual machine has it only where the cloud allows nested virtualisation, which differs by cloud and machine type. gVisor needs none, and is the fallback where KVM is missing.

The control plane needs nothing for this beyond choosing hosts: a profile whose host runs microVM sandboxes gives its runs microVMs.

### 4. Hosts on demand

A host is started when runs wait for a place and none is free, and stopped when it has had no session for a while.

- **One provider of machines first,** behind a small trait in the server only once there is a second: something that starts a machine from an image with `aw serve` on it, answers its address, and stops it.
- **A run waits while a host starts,** with `waiting_for` saying so, as a queued run says why it waits today.
- **A floor and a ceiling:** at least `min` hosts kept warm, so a run rarely waits, and at most `max`, so a mistake cannot start a hundred.
- **A host is stopped only when empty,** never with a session on it.
- **Costs counted:** each host's running time recorded, so the Overview can show what sandboxes cost beside what models cost.

#### 4a. On Hetzner Cloud

Amended on 2026-12-12: the first provider is Hetzner Cloud, chosen over a provider of microVMs (question 1). Its servers are ordinary virtual machines that start in about a minute, and are billed by the hour started, rounded up, until deleted; a server powered off is still billed. The design follows from that.

- **A pool, named by a profile.** A provider profile whose `service_url` is `pool:hetzner` names the pool's hosts, not one address: its runs are placed, as in section 2, on the pool's hosts that answer. Hosts named in `FELLA_SERVICES` stay as they are, beside it.
- **Settings, the operator's, read when the server starts:**

  | Variable | What it sets |
  |---|---|
  | `FELLA_HETZNER_TOKEN` | The Hetzner Cloud API token, of a project used for sandbox hosts alone |
  | `FELLA_HETZNER_TYPE`, `FELLA_HETZNER_LOCATION` | The server type, such as `cpx32`, and the location, such as `fsn1` |
  | `FELLA_HOSTS_MIN`, `FELLA_HOSTS_MAX` | The floor and the ceiling: 0 and 3 unless set |
  | `FELLA_HOST_RUNS` | The runs one host takes at once: 4 unless set |

  The token is the operator's, as `FELLA_AW_KEY` is, and the server reads it from its environment. The broker keeps the keys a project's agents use, which this is not.
- **Starting.** When a run waits and every pool host has `FELLA_HOST_RUNS` runs going, and fewer than `max` hosts exist or are starting, the server starts one. The run waits with `waiting_for` saying `a sandbox host is starting`, and is placed on the host once it answers. A host that has not answered within 10 minutes is deleted and another started; a create Hetzner refuses (no capacity, a limit) is told once to the project's admins, and retried with the waits growing.
- **What a host runs.** Ubuntu, and cloud-init `user_data` that installs Docker, gVisor, and agent-workspace's release, and starts `aw serve --docker-runtime runsc` over HTTPS. Servers from Hetzner's ordinary types are virtual machines without KVM, so gVisor, not Kata.
- **Its certificate.** The server keeps an authority of its own, made the first time and kept in its data folder, readable by it alone. For each host it reserves the address first (a Hetzner primary IP), signs a certificate for that address, and creates the server with the address and the certificate and its key in `user_data`. The server trusts its authority for pool hosts, as `FELLA_SERVICES_CA` does for others. `user_data` is readable by anyone with the token, which is why the token is for a project of sandbox hosts alone.
- **Its key.** Each host gets an agent-workspace key of its own, made with it and kept by the server, so one host's key reaches no other.
- **Stopping.** A host with no session, and above `min`, is deleted in the last 10 minutes of the hour it is billed for: deleting it sooner saves nothing, and later starts another hour. A host is never deleted with a session on it. Its address is released with it.
- **On a restart** the server lists the pool's servers by their label, `agentfellows-pool=<server id>`, and takes them back, so none is left running unseen.
- **Costs counted:** each host's start and end are kept, with the hours billed, from the server type's hourly price as Hetzner's API answers it.
- **Built** on 2026-12-12 in `hetzner.rs` and `host_pool.rs`, with migration 60. Where it differs from the above:
  - A create Hetzner refuses is shown on the Health page, with the next try, in place of being told to admins: the pool is the server's, not a project's, so there are no one project's admins to tell.
  - Each host's `user_data` carried the model provider's key at first (`FELLA_HOST_MODEL_KEY`), as each host's agent-workspace calls the model. Replaced, before any host ran on Hetzner, by the model relay of section 4b.
  - The hosts' images come from `FELLA_HOST_REGISTRY` at `FELLA_HOST_VERSION`. While releases are parked, they are private images pushed by hand, and each host signs in with `FELLA_HOST_REGISTRY_USER` and a token that can only read them (`FELLA_HOST_REGISTRY_TOKEN`), then signs out and removes the token before agent-workspace starts. The token is in the host's `user_data`, as its certificate's key is.
  - Tried against Hetzner on 2026-12-12, a `cx23` in `hel1`, with a control plane on another machine reached through a tunnel and DeepSeek's Anthropic API behind the relay. The first hosts ran none of their startup commands: one held `: `, which YAML reads as a mapping, so cloud-init refused the list (fixed, with a test). Then: the host was ready 2 minutes after its first command, pulled private images signed in and signed out, served agent-workspace over HTTPS with the pool's certificate, and ran a `claude-code` run under gVisor (`uname` in the sandbox: `4.19.0-gvisor`) whose model calls went through the relay; a sandbox asking Hetzner's metadata address for the host's `user_data` was refused (403), which the host itself reads (200); the idle host was deleted with its address through Hetzner's API. Found too: `cpx31` is no longer offered in Hetzner's European locations, so the default is `cpx32`; and a host needs an SSH key to be looked into, so `FELLA_HETZNER_SSH_KEYS`.
  - Tested by `tests/host_pool.rs` against a stand-in for Hetzner's API and a stand-in agent-workspace: a quiet system starts no host; a run waits, saying so, and runs on the host once it answers; the ceiling holds; an idle host is kept early in its billed hour and deleted near its end; a server left behind is taken back.

#### 4b. The model relay

Amended on 2026-12-12. Each host's agent-workspace calls the model, and section 4a first gave each host the model provider's key in its `user_data`. That put the key on every host, readable by anyone with the Hetzner project's token, by a sandbox that escapes, and by anyone who breaks into a host, and a key that leaked could not be revoked without changing it everywhere. Keys belong with the broker (RFC 0002), so the hosts hold none:

- **Each host calls the model through its server.** Its agent-workspace's `--upstream` is the server's relay, `/v1/model` beside `FELLA_TOOLS_URL`, which must be `https://` with a pool. agent-workspace sends each call there as it would to the provider, with `AW_UPSTREAM_API_KEY` as `x-api-key`.
- **That key is the host's own:** another HMAC of the pool's secret, over the host's address, not the key the server reaches the host with. The server takes a call only with the key of a host that is starting or ready, compared in constant time; a deleted host's key stops working with it.
- **The broker adds the key.** The server hands the call over the broker's socket, and the broker, the one program that reads keys, adds the provider's key and sends it on. The provider and key are the operator's, `FELLA_RELAY_MODEL_URL` (Anthropic's API unless set) and `FELLA_RELAY_MODEL_KEY`, in the broker's environment alone, as the pool is the server's and not a project's. `fella-broker run` takes them out of the program it starts.
- **Only model calls pass:** `POST /v1/messages` and `/v1/messages/count_tokens`, with `content-type`, `accept`, `anthropic-version` and `anthropic-beta`, a body of at most 32 MiB. The reply streams back as it comes. A refusal is in Anthropic's form, so the harness says why.
- **Costs:** model traffic goes through the control plane, one hop more, and the server must be reachable from the hosts over HTTPS, which `FELLA_TOOLS_URL` already needs. In return every model call of the pool passes one place, where it can later be counted or limited per host.
- **Built** on 2026-12-12 in `relay.rs` of the server, with `host_pool.rs`. Tested by `tests/host_pool.rs` with a real broker and a stand-in provider: a host's call and its streamed reply pass, the provider sees the broker's key and only the model's headers; the key the server reaches a host with, another host's, a malformed one and none are refused; a deleted host's key is refused; no host's `user_data` holds the model key.

## Not in this RFC

- **Running the control plane without a server.** It holds sessions, the gateway and the broker, and stays a long-running program.
- **A hosted AgentFellows.** Hosts run in the operator's own account.
- **Moving a run between hosts.** A host that fails loses its runs, as a machine that fails does today.

## What does not change

- `/v1` for applications, runs, holds, budgets and the console.
- The gateway, the edge and the broker: keys stay with the broker, tool calls go through the gateway, and a sandbox reaches only its edge.
- A system on one machine: with no sandbox host named, everything runs as it does today.

## Steps

1. **Sandbox hosts apart.** `FELLA_TOOLS_URL` in the guide's settings, the guide page "Sandbox hosts", a compose file for a host, and the chart's host Deployment. Built: `deploy/compose.yaml` includes `control-plane.yaml` and `sandbox-host.yaml`, which run the halves apart, a host's agent-workspace on loopback behind a proxy with TLS; the chart's `sandbox.apart` was refused at first, since agent-workspace listened on loopback only, found when CI first ran the chart that way; with agent-workspace's TLS (its RFC 0025), it runs the host over HTTPS with a certificate and an authority the chart makes, which the server trusts through `FELLA_SERVICES_CA`; the server warns when it starts if a host elsewhere cannot reach it at `FELLA_TOOLS_URL`, or either way is not `https://`. Exit: a run on a profile whose host is another machine starts, calls a tool, reads its inputs and ends, and its events show on its console page.
2. **Several hosts for one profile.** Placement by free places, the host kept with the run, a host's health, and the hosts on the Health page. Built: a profile's `hosts`, the first its `service_url`; a run's `host`, kept from its start; each new run on the answering host with the fewest of the server's runs going, a server-wide count, since a host's own places are not yet known; each host asked how it is about every 15 seconds (`agent_runtime.sandbox_hosts`), its runs ended `lost` after about five minutes of silence; each host a part of `/v1/health/parts`. Exit: with two hosts and one stopped mid-run, new runs go to the other, and the stopped host's runs end `lost`.
3. **MicroVM sandboxes,** in Agent Workspace's own RFC and release. Exit: a run on a host with the microVM kind runs with a kernel of its own, and a process in it sees no other session. Agent Workspace's RFC also takes TLS of its own, which a sandbox host in a Pod apart needs.
4. **Hosts on demand,** with one provider of machines, Hetzner Cloud (section 4a). Exit, against a stand-in for Hetzner's API in the server's tests: a quiet system runs no host; a run asked for starts one, waits for it with `waiting_for` saying so, and runs on it; the host is deleted near the end of its billed hour when idle, never with a session; the ceiling holds; a restart takes back the pool's servers; the hosts hold no model key and call the model through the server's relay (section 4b). Then once against Hetzner itself, with the operator's token.

Each step is tried against a control plane and a host on two machines.

## Exit criteria

- A system's control plane runs on a small machine, and its sandboxes elsewhere.
- No run's code shares a kernel with another run's, on Linux as on a Mac.
- The Helm chart runs with no privileged Pod.
- A system with no runs for a night runs only its control plane that night.

## Questions

Answered on 2026-12-11, each as recommended: a provider that starts microVMs from an image in seconds and bills by the second (changed on 2026-12-12 to Hetzner Cloud, section 4a); Kata first, with gVisor where a host has no KVM; a run on a host stopped by mistake is lost, as today; and a sandbox host takes requests from its own server alone.

1. **The first provider of machines for step 4.** Recommended: one with an API that starts a microVM from an image in seconds and bills by the second, since that is what step 4 needs. The other way starts with a cloud's ordinary virtual machines, slower to start and found in every account.
2. **Kata or gVisor first for step 3.** Recommended: Kata, for a kernel of each session's own, with gVisor where a host has no KVM. The other way starts with gVisor, which runs anywhere, with a kernel in user space shared by no one but less apart than a virtual machine.
3. **Where a long run lives when its host is stopped by mistake.** Recommended: it is lost, as today, and the operator sees why. The other way keeps sessions able to move, which needs their workspace kept off the host.
4. **Whether step 1's host takes requests from the server alone.** Recommended: yes, by firewall and its key. The other way lets several control planes share hosts, which needs each session kept apart by project on the host.
