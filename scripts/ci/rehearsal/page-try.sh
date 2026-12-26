#!/usr/bin/env bash
# What an agent of the cluster can check of a page, in the real image: runs the pack's own `code-try` on a small page, with
# the network restricted as the guide advises. The browser must open the page, click, and report an error of the page; it
# must not reach a host outside the list. A module of npm in C++ must build with the registry alone. Rust must build, test and check a program. PHP must have what a project's tests usually ask, and a database must start.
# Usage: page-try.sh <path of code-try>. Needs Docker and the image `code-image` builds. Test code.
set -euo pipefail
try="$(readlink -f "$1")"
dir="$(mktemp -d)"; trap 'rm -rf "$dir"' EXIT
mkdir "$dir/repo"
printf 'project=page\nbranch=fleet/page-20260101-0000\nbase=%040d\nsent=0\n' 0 > "$dir/repo/.talixio-take"
cat > "$dir/repo/index.html" <<'HTML'
<!doctype html><title>Page</title><button>Add</button><output>0</output>
<script>
document.querySelector('button').onclick = () => { document.querySelector('output').textContent = '1'; missing(); };
</script>
HTML
cat > "$dir/try.sh" <<'SH'
# no right to use, none to be had from a program it starts
[ "$(grep -cE '^(Cap(Inh|Prm|Eff|Amb):[[:space:]]*0+|NoNewPrivs:[[:space:]]*1)$' /proc/self/status)" = 5 ] && echo 'no right' || grep -E '^(Cap|NoNew)' /proc/self/status
php -r 'if (PHP_VERSION_ID < 80400) { echo "PHP is ", PHP_VERSION, "\n"; exit(1); } foreach (["curl", "gd", "mbstring", "pdo_sqlite", "sqlite3", "dom", "zip"] as $e) if (!extension_loaded($e)) { echo "PHP lacks $e\n"; exit(1); } echo "php ok\n";'
curl --version | head -n 1 | grep -o "^curl [0-9]*" && git --version
psql "$(postgres-start page_test)" -Atc "SELECT 'database ' || current_database()"
# its ready-made file is on GitHub, out of reach: it is built here
( mkdir "$HOME/native" && cd "$HOME/native" && npm init -y && npm install --no-audit --no-fund bcrypt@5.1.1 ) > /tmp/native.log 2>&1 || tail -n 20 /tmp/native.log
( cd "$HOME/native" && node -e "console.log('native module:', require('bcrypt').compareSync('a', require('bcrypt').hashSync('a', 4)))" )
( mkdir "$HOME/crate" && cd "$HOME/crate" && printf '[toolchain]\nchannel = "stable"\ncomponents = ["rustfmt", "clippy"]\n' > rust-toolchain.toml && cargo init -q --lib --name crate_try && cargo test -q && cargo clippy -q -- -D warnings && cargo fmt --check && echo 'rust ok' ) 2>&1 | tail -n 20
python3 -m venv "$HOME/venv" && "$HOME/venv/bin/pip" --version >/dev/null && composer --version >/dev/null 2>&1 && echo 'pip and composer ok'
# its account may add the version a project asks for; the list of this try does not let it download one
[ -w "$RUSTUP_HOME/toolchains" ] && echo 'toolchains writable'
php -S 127.0.0.1:8000 >/dev/null 2>&1 &
sleep 1
cat > /tmp/page.cjs <<'JS'
const { chromium } = require('playwright');
(async () => {
  const browser = await chromium.launch({ executablePath: process.env.CHROME_BIN });
  const page = await browser.newPage();
  page.on('pageerror', (error) => console.log('page error:', error.message));
  await page.goto('http://127.0.0.1:8000/');
  await page.click('button');
  console.log('output:', await page.textContent('output'));
  console.log('picture:', (await page.screenshot()).length > 1000);
  const out = await page.goto('https://example.com/', { timeout: 15000 }).then((r) => r.status(), () => 'refused');
  console.log('outside:', out);
  await browser.close();
  // past the proxy, straight to an address: the wall, not the proxy, is what stops it
  const direct = await chromium.launch({ executablePath: process.env.CHROME_BIN, args: ['--no-proxy-server'] });
  const past = await (await direct.newPage()).goto('https://1.1.1.1/', { timeout: 15000 }).then((r) => r.status(), () => 'refused');
  console.log('past the proxy:', past);
  await direct.close();
})();
JS
node /tmp/page.cjs
# Claude Code writes its scripts under /tmp and starts them
printf '#!/bin/sh\necho "script of tmp started"\n' > /tmp/own.sh; chmod +x /tmp/own.sh; /tmp/own.sh
[ -e "$HOME/.page-opened" ] && echo 'browser noted'
SH
said="$(env -i PATH="$PATH" TMPDIR="$dir" TALIXIO_AGENT=/opt/talixio/talixio-agent CODE_SSH_KEY=this-machine \
    CODE_PROJECTS='page=https://forge.invalid/page|worker' CODE_EGRESS_HOSTS=registry.npmjs.org bash "$try" "$dir/repo" "$dir/try.sh" 2>&1)" || { echo "$said"; exit 1; }
echo "$said"
for line in 'script of tmp started' 'browser noted' 'no right' 'curl 8' 'git version 2.4' 'php ok' 'rust ok' 'pip and composer ok' 'toolchains writable' 'database page_test' 'native module: true' 'page error: missing is not defined' 'output: 1' 'picture: true' 'outside: refused' 'past the proxy: refused' 'ended with status 0'; do
    grep -qF "$line" <<< "$said" || { echo "page-try: \"$line\" is missing" >&2; exit 1; }
done
