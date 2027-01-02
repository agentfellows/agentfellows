# Adds Claude Code to the sandbox base, on the machine that runs agents.
#
# Claude Code is Anthropic's own program and is not open source, so no image
# of ours holds it. A start that was asked to (FELLA_CLAUDE_CODE=on with
# Compose, sandbox.claudeCode with Helm, FELLA_HOST_CLAUDE_CODE=on for rented
# hosts) builds this on the base it pulled:
#
#   docker build --build-arg BASE=ghcr.io/agentfellows/sandbox-base:VERSION - < claude-code.Dockerfile
#
# The aw image carries this file, at /usr/share/agentfellows. The version is
# fixed, so every machine of a release installs the same Claude Code. Raise it
# at a release: `npm view @anthropic-ai/claude-code version` prints the newest.
ARG BASE
FROM $BASE
# The install needs root, and the agent runs as node.
USER root
RUN npm install -g @anthropic-ai/claude-code@2.1.358
USER node
