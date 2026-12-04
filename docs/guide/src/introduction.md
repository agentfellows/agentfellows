# AgentFellows

AgentFellows is open-source infrastructure for applications that run AI agents. It is one server with one API, `/v1`, and the command `fella` that runs it on your machine.

Your application asks for a run. The server checks that the agent may work now and can afford to, starts it on the model you chose, and keeps a record of what it did. In between:

- **Agents never see a key.** A separate program, the broker, holds the keys to outside services and makes the calls.
- **Actions that matter wait for a person,** who approves or declines them, by default with a passkey.
- **Spending has limits,** checked before each run starts.
- **Every change is recorded** in an audit log anyone can verify.

## Where it stands

There is no release yet: you build it from source, and the API may still change. `fella up` runs on macOS and Linux; starting at login is for macOS only.

Start with the [quickstart](quickstart.md).
