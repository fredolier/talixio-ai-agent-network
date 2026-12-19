# The tools of the publish pack (linkedin-post, mastodon-post, bluesky-post, site-publish, mail-campaign, site-stats): python3 and the certificate authorities. Built by
# `build-image publish` (pack "docker"), which adds the agent and the installed packs.
FROM debian:stable-slim
RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates python3 \
 && rm -rf /var/lib/apt/lists/* \
 && useradd --uid 65532 --no-create-home --home-dir /tmp talixio
