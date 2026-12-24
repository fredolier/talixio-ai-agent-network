# The tools of the park pack (park-status, park-create, park-run, park-put, park-extend, park-remove): python3 and the ssh client.
# Built by `build-image park` (pack "docker"), which adds the agent and the installed packs.
FROM debian:stable-slim
RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates python3 openssh-client \
 && rm -rf /var/lib/apt/lists/* \
 && useradd --uid 65532 --no-create-home --home-dir /tmp talixio
