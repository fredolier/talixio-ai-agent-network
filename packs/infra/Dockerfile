# The tools of the infra pack (infra-state, infra-cve): python3 and the certificate authorities. Built by
# `build-image infra` (pack "docker"), which adds the agent and the installed packs.
FROM debian:stable-slim
RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates python3 \
 && rm -rf /var/lib/apt/lists/* \
 && useradd --uid 65532 --no-create-home --home-dir /tmp talixio
