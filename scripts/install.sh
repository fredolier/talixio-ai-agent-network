#!/bin/sh
# Installs talixio-agent (Linux, macOS): downloads this system's executable, checks its checksum, puts it in a folder
# of the user's. Nothing is started, nothing asks for root.
#   TALIXIO_VERSION=0.10.0      a given version (default: the latest)
#   TALIXIO_INSTALL_DIR=…       where to put it (default: ~/.local/bin)
#   TALIXIO_REPO=owner/name     the repository the releases come from (default: the project's)
#   TALIXIO_GITHUB_TOKEN=…      when that repository is private: a fine-grained token, Contents: Read on it alone. The
#                               files are then read through GitHub's API; the token goes to api.github.com only, never
#                               to the storage the API redirects to, and never on a command line.
set -eu

API="https://api.github.com"

main() {
    repo="${TALIXIO_REPO:-fredolier/talixio-ai-agent-network}"
    case "$repo" in
        */*/* | .* | */.* | *[!A-Za-z0-9_./-]*) echo "Invalid repository: $repo (expected: owner/name)." >&2; exit 1 ;;
        */*) ;;
        *) echo "Invalid repository: $repo (expected: owner/name)." >&2; exit 1 ;;
    esac
    case "$(uname -s)" in
        Linux) os=linux ;;
        Darwin) os=macos ;;
        *) echo "System not supported: $(uname -s). On Windows: install.ps1." >&2; exit 1 ;;
    esac
    case "$(uname -m)" in
        x86_64 | amd64) cpu=x86_64 ;;
        aarch64 | arm64) cpu=aarch64 ;;
        *) echo "Processor not supported: $(uname -m)." >&2; exit 1 ;;
    esac
    name="talixio-agent-$os-$cpu"
    version="${TALIXIO_VERSION:-}"
    case "$version" in
        "") tag=""; base="https://github.com/$repo/releases/latest/download" ;;
        *[!0-9.]*) echo "Invalid version: $version (expected: 0.10.0)." >&2; exit 1 ;;
        *) tag="v$version"; base="https://github.com/$repo/releases/download/v$version" ;;
    esac
    dir="${TALIXIO_INSTALL_DIR:-$HOME/.local/bin}"
    tmp="$(mktemp -d)"
    trap 'rm -rf "$tmp"' EXIT

    echo "Downloading $name…"
    if [ -n "${TALIXIO_GITHUB_TOKEN:-}" ]; then
        (umask 077 && printf 'Authorization: Bearer %s\n' "$TALIXIO_GITHUB_TOKEN" > "$tmp/auth")
        if [ -n "$tag" ]; then rel="$API/repos/$repo/releases/tags/$tag"; else rel="$API/repos/$repo/releases/latest"; fi
        curl --proto '=https' --tlsv1.2 -fsSL -H @"$tmp/auth" -H 'Accept: application/vnd.github+json' -o "$tmp/release.json" "$rel" \
            || { echo "The release cannot be read (a token without access to $repo, or no such release)." >&2; exit 1; }
        private_get "$name" "$tmp/$name"
        private_get SHA256SUMS "$tmp/SHA256SUMS"
    else
        curl --proto '=https' --tlsv1.2 -fsSL -o "$tmp/$name" "$base/$name"
        curl --proto '=https' --tlsv1.2 -fsSL -o "$tmp/SHA256SUMS" "$base/SHA256SUMS"
    fi
    wanted="$(awk -v n="$name" '$2 == n { print $1 }' "$tmp/SHA256SUMS")"
    if command -v sha256sum >/dev/null 2>&1; then
        got="$(sha256sum "$tmp/$name" | cut -d' ' -f1)"
    else
        got="$(shasum -a 256 "$tmp/$name" | cut -d' ' -f1)"
    fi
    if [ -z "$wanted" ] || [ "$wanted" != "$got" ]; then
        echo "Unexpected checksum for $name: nothing installed." >&2
        exit 1
    fi

    mkdir -p "$dir"
    chmod 755 "$tmp/$name"
    mv "$tmp/$name" "$dir/talixio-agent"
    echo "Installed: $dir/talixio-agent"
    case ":$PATH:" in
        *":$dir:"*) ;;
        *) echo "Add $dir to your PATH to call it by its name." ;;
    esac
    echo "Next: write talixio.toml (template: talixio.example.toml in the release), then"
    echo "  talixio-agent root --config talixio.toml"
}

# private_get <file> <output>: a file of the release in $tmp/release.json, by its API address; the API answers with a
# redirect to a signed storage link, followed WITHOUT the token.
private_get() {
    url="$(tr ',{}' '\n\n\n' < "$tmp/release.json" \
        | sed -n -e 's/^ *"url": *"\(https:[^"]*\/releases\/assets\/[0-9][0-9]*\)".*/U \1/p' -e 's/^ *"name": *"\([^"]*\)".*/N \1/p' \
        | awk -v n="$1" '$1 == "U" { u = $2; next } $1 == "N" && u != "" { if ($2 == n) { print u; exit } u = "" }')"
    case "$url" in
        "$API/repos/"*) ;;
        *) echo "No file $1 in the release." >&2; exit 1 ;;
    esac
    loc="$(curl --proto '=https' --tlsv1.2 -fsS -H @"$tmp/auth" -H 'Accept: application/octet-stream' -o "$2" -w '%{redirect_url}' "$url")" \
        || { echo "$1 cannot be read." >&2; exit 1; }
    case "$loc" in
        "") ;;   # the API gave the file itself
        https://*) curl --proto '=https' --tlsv1.2 -fsSL -o "$2" "$loc" ;;
        *) echo "$1: unexpected download address from GitHub." >&2; exit 1 ;;
    esac
}

main "$@"
