# syntax=docker/dockerfile:1
#
# fotela in a container: the folder of a Linux release archive, unchanged, on
# Debian. release.yml builds it from the archives it has just checked, so
# nothing here is compiled. The build context holds the start script and one
# unpacked archive per platform, named for Docker's platform:
#
#   <context>/fotela-start          (docker/fotela-start)
#   <context>/linux/amd64/fotela/   (fotela-<version>-linux-x86_64)
#   <context>/linux/arm64/fotela/   (fotela-<version>-linux-arm64)
#
# The data directory is the volume /data. Without arguments the image serves,
# and sets an empty data directory up first; with arguments it is `fotela`:
# docker/fotela-start, docs/guides/installing.md.
# The same image runs the search helper for a fotela on another computer
# (`--entrypoint fotela-search`, `serve --listen 0.0.0.0:8471 --models /models`),
# its models and pairing in the volume /models. It runs a photo worker too
# (`--entrypoint fotela-worker`, `serve --listen 0.0.0.0:8472 --data /worker`),
# its key and households in the volume /worker: docker/compose.worker.yaml.
FROM debian:trixie-slim

ARG TARGETPLATFORM
ARG VERSION=unknown
LABEL org.opencontainers.image.title=fotela \
      org.opencontainers.image.description="A file-first personal photo library" \
      org.opencontainers.image.source=https://github.com/fotela-app/fotela \
      org.opencontainers.image.licenses=AGPL-3.0-only \
      org.opencontainers.image.version=$VERSION

# tini as PID 1: fotela installs no SIGTERM handler outside lease mode, and a
# PID 1 without one ignores `docker stop` until it is killed. ca-certificates:
# the store fotela-search checks the search model's download against (the
# user, 2026-12-17); nothing connects anywhere unless an administrator asks.
RUN apt-get update \
 && apt-get install -y --no-install-recommends tini ca-certificates \
 && rm -rf /var/lib/apt/lists/* \
 && useradd --system --uid 1000 --user-group --home-dir /data --no-create-home fotela \
 && mkdir -p /data /models /worker/scratch \
 && chown fotela:fotela /data /models /worker /worker/scratch

COPY ${TARGETPLATFORM}/fotela/ /opt/fotela/
COPY fotela-start /usr/local/bin/fotela-start
ENV FOTELA_DATA=/data PATH=/opt/fotela:$PATH
VOLUME /data
USER fotela
EXPOSE 8470 8471 8472
ENTRYPOINT ["tini", "--", "fotela-start"]
