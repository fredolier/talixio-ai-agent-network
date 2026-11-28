# The tools of the audit commands: git, bash, python3. Built by `build-image audit` (pack
# "docker"), which adds the agent and the installed packs.
FROM debian:stable-slim
RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates git python3 \
 && rm -rf /var/lib/apt/lists/* \
 && useradd --uid 65532 --no-create-home --home-dir /tmp talixio
