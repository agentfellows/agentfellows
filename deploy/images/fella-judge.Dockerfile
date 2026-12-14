# fella-judge: a command judge for RFC 0066's guarded shell, run on the
# deploy's own machine. llama.cpp's server, with a start script that fetches
# the model the first time and checks it. The image holds no model: it is
# fetched into /models, a volume, so the image stays small, a deploy can
# choose another model, and no model is redistributed here.
#
#   docker build -f deploy/images/fella-judge.Dockerfile -t fella-judge .
#   docker run -v judge-models:/models -p 127.0.0.1:8080:8080 fella-judge
#
# A project's judge connection then reads: way openai, url
# http://127.0.0.1:8080/v1, model qwen3.5-9b. It answers anyone who reaches
# it, with no key: keep it where only the broker does.
#
# llama.cpp at a fixed build, for amd64 and arm64; CPU only.
FROM ghcr.io/ggml-org/llama.cpp:server-b13258@sha256:9547102e04ebb17443c8251ee0dd7fddfe4ecfe5a770d8a8dfba6ad12abc84b0

COPY deploy/images/judge-start.sh /usr/local/bin/judge-start
COPY LICENSE NOTICE /usr/share/doc/agentfellows/

# Not root. The model lives under /models, which a deploy mounts.
RUN useradd --system --uid 10001 --home-dir /models --no-create-home fella \
	&& mkdir /models && chown fella:fella /models
USER fella
# The base image's folder: llama-server finds its libraries there.
WORKDIR /app

EXPOSE 8080
ENTRYPOINT ["judge-start"]
