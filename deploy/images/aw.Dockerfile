# agent-workspace's aw, beside the Docker client it starts sandboxes with,
# from the same package as agentfellows.Dockerfile:
#
#   docker build -f deploy/images/aw.Dockerfile \
#     --build-context dist=DIR .
#
# DIR holds a package's programs in a folder per architecture, amd64 and
# arm64, as scripts/images.sh and the release workflow lay them out.
#
# It drives the host's Docker through its socket, so it runs as root, and the
# socket gives it the host's Docker: give it to this container alone.
FROM docker:28-cli

# aw is built without cgo, so it runs on Alpine's libc.
ARG TARGETARCH
COPY --from=dist $TARGETARCH/aw /usr/local/bin/aw
COPY LICENSE NOTICE /usr/share/doc/agentfellows/
COPY --from=dist $TARGETARCH/THIRD-PARTY-LICENSES /usr/share/doc/agentfellows/
# What a start builds Claude Code's image with, when it was asked to.
COPY deploy/images/claude-code.Dockerfile /usr/share/agentfellows/claude-code.Dockerfile

ENTRYPOINT ["aw"]
CMD ["serve"]
