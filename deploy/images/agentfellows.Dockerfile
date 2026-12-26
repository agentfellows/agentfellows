# The server, the broker and fella-fs, from a package that scripts/package.sh
# built. The release workflow builds it for each architecture:
#
#   docker build -f deploy/images/agentfellows.Dockerfile \
#     --build-context dist=DIR .
#
# DIR holds a package's programs in a folder per architecture, amd64 and
# arm64, as scripts/images.sh and the release workflow lay them out.
#
# One image runs any of them, chosen by the command; the default is the server.
# Trixie: its C library is newer than any runner the programs are built on.
FROM debian:trixie-slim

# git: the server fetches plugins with it. ca-certificates: every outside call
# is over TLS.
RUN apt-get update \
	&& apt-get install -y --no-install-recommends ca-certificates git \
	&& rm -rf /var/lib/apt/lists/*

ARG TARGETARCH
COPY --from=dist $TARGETARCH/fella-server $TARGETARCH/fella-broker $TARGETARCH/fella-fs /usr/local/bin/
COPY LICENSE NOTICE /usr/share/doc/agentfellows/
COPY --from=dist $TARGETARCH/THIRD-PARTY-LICENSES /usr/share/doc/agentfellows/

# Not root. The broker's socket, keys and plugins live under /data, which a
# deploy mounts and shares between the server and the broker.
RUN useradd --system --uid 10001 --home-dir /data --create-home fella
USER fella
WORKDIR /data

ENTRYPOINT []
CMD ["fella-server", "serve"]
