# The image code sessions run in: git, Claude Code at a pinned version, what a project's tests need (node, Python, PHP,
# PostgreSQL, a browser driven by Playwright, a compiler for npm modules in C++), the session script and the managed settings Claude Code cannot override. Built by code-image as talixio-code:<pack version>.
FROM node:22-bookworm-slim
ARG CLAUDE_CODE_VERSION=2.1.352
ARG PLAYWRIGHT_VERSION=1.65.2
RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates git iptables python3 ripgrep util-linux \
      chromium fonts-liberation g++ make php-cli php-curl php-gd php-mbstring php-sqlite3 php-xml php-zip postgresql \
 && rm -rf /var/lib/apt/lists/* \
 && npm install -g "@anthropic-ai/claude-code@${CLAUDE_CODE_VERSION}" "playwright@${PLAYWRIGHT_VERSION}" \
 && npm cache clean --force \
 && useradd --uid 65532 --create-home --home-dir /home/agent agent \
 && mkdir -p /run/talixio /work /etc/claude-code /home/agent/.claude /home/agent/.signin \
 && chown agent:agent /home/agent/.claude /home/agent/.signin \
 && chmod 700 /home/agent/.claude /home/agent/.signin \
 && chmod 700 /run/talixio \
 && chmod 755 /work
COPY managed-settings.json /etc/claude-code/managed-settings.json
COPY session.sh /usr/local/bin/talixio-code-session
COPY postgres-start page-browser /usr/local/bin/
COPY egress.js /usr/local/lib/talixio/egress.js
COPY account.js account.sh answer.js board.js open-pr.js live.sh worker.sh live-login.js live-screen.js live-settings.json /usr/local/lib/talixio/
RUN chmod 0644 /etc/claude-code/managed-settings.json && chmod 0755 /usr/local/bin/talixio-code-session /usr/local/bin/postgres-start /usr/local/bin/page-browser && chmod 0644 /usr/local/lib/talixio/*
USER 0:0
WORKDIR /work
ENTRYPOINT ["/usr/local/bin/talixio-code-session"]
