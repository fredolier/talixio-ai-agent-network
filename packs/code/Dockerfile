# The image code sessions run in: git, Claude Code at a pinned version, what a project's tests need (node, Python, PHP,
# PostgreSQL, a browser driven by Playwright, Rust, a compiler for npm modules in C++), the session script and the managed settings Claude Code cannot override. Built by code-image as talixio-code:<pack version>.
# One image for every project: the containers share it on the disk, and a tool that is not used takes no memory. What only one
# project needs is installed by its own « tools.sh setup » (session.sh).
FROM rust:1.100.1-slim-trixie AS rust
# many projects ask for « stable » (rust-toolchain.toml): it is this version, instead of a download at each container
RUN rustup component add clippy rustfmt && cd /usr/local/rustup/toolchains && host="$(rustc -vV | sed -n 's/^host: //p')" && ln -s "$RUST_VERSION-$host" "stable-$host"
# rust's image leaves its programs open to every account
RUN chmod -R go-w /usr/local/rustup /usr/local/cargo

FROM node:22-trixie-slim
ARG CLAUDE_CODE_VERSION=2.1.352
ARG PLAYWRIGHT_VERSION=1.65.2
RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates curl git iptables python3 ripgrep util-linux \
      chromium fonts-liberation cmake g++ libssl-dev make pkg-config python3-pip python3-venv \
      composer php-cli php-curl php-gd php-mbstring php-sqlite3 php-xml php-zip postgresql \
 && rm -rf /var/lib/apt/lists/* \
 && npm install -g "@anthropic-ai/claude-code@${CLAUDE_CODE_VERSION}" "playwright@${PLAYWRIGHT_VERSION}" \
 && npm cache clean --force \
 && useradd --uid 65532 --create-home --home-dir /home/agent agent \
 && useradd --uid 65531 --no-create-home --home-dir /work/apart/run apart \
 && mkdir -p /run/talixio /work /etc/claude-code /home/agent/.claude /home/agent/.signin \
 && chown agent:agent /home/agent/.claude /home/agent/.signin \
 && chmod 700 /home/agent/.claude /home/agent/.signin \
 && chmod 700 /run/talixio \
 && chmod 755 /work
# the account of the sessions owns the toolchains: rustup adds there the version a project asks for (rust-toolchain.toml)
COPY --from=rust --chown=65532:65532 /usr/local/rustup /usr/local/rustup
COPY --from=rust /usr/local/cargo/bin/rustup /usr/local/bin/rustup
RUN for tool in cargo cargo-clippy cargo-fmt clippy-driver rustc rustdoc rustfmt; do ln -s rustup "/usr/local/bin/$tool"; done
COPY managed-settings.json /etc/claude-code/managed-settings.json
COPY session.sh /usr/local/bin/talixio-code-session
COPY postgres-start page-browser run-apart /usr/local/bin/
COPY egress.js /usr/local/lib/talixio/egress.js
COPY account.js account.sh answer.js apart.sh board.js checks.js forge.js forge.sh held.js open-pr.js live.sh merge.js worker.sh live-login.js live-screen.js live-settings.json /usr/local/lib/talixio/
RUN chmod 0644 /etc/claude-code/managed-settings.json && chmod 0755 /usr/local/bin/talixio-code-session /usr/local/bin/postgres-start /usr/local/bin/page-browser /usr/local/bin/run-apart && chmod 0644 /usr/local/lib/talixio/*
# what every account may write, the code nobody trusts may too (apart.sh): nothing but what a session closes when it starts
RUN if [ -d /var/lib/php/sessions ]; then chown 0:65532 /var/lib/php/sessions && chmod 1770 /var/lib/php/sessions; fi \
 && open="$(setpriv --reuid=65531 --regid=65531 --clear-groups find / -xdev \( -path /proc -o -path /tmp -o -path /var/tmp -o -path /run/lock \) -prune -o ! -type l ! -type c -writable -print 2>/dev/null | head -n 20)" \
 && if [ -n "$open" ]; then echo "the second account may write: $open" >&2; exit 1; fi
USER 0:0
WORKDIR /work
ENTRYPOINT ["/usr/local/bin/talixio-code-session"]
