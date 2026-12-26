// Says which files of a code session's work are left to a person instead of being merged by the fleet. Run by forge.sh as root, in
// root's copy of the repository: it reads names and contents, and runs nothing of them. What the CI runs is read in the project's
// branch, never in the work, which would otherwise choose its own judge. When in doubt a file is held: a person then merges.
// Environment: REPO (root's copy), FROM (the branch merged into), COMMIT, CI_PATHS (what drives the CI, one path per line).
// Prints one name per line. Ends with 0, or another code when it cannot be known.
"use strict";
const { execFileSync } = require("child_process");
const { REPO, FROM, COMMIT, CI_PATHS = "" } = process.env;
const LARGE = 1 << 20;   // a file larger than this is not a script
const git = (args, input) => execFileSync("git", ["-C", REPO, ...args], { input, maxBuffer: 1 << 28, env: { PATH: process.env.PATH, GIT_CONFIG_NOSYSTEM: "1", GIT_CONFIG_GLOBAL: "/dev/null" } });
const base = (p) => p.slice(p.lastIndexOf("/") + 1);

// What only a person merges, wherever it is
const NEVER = [
  // what agents are told, and who must review
  /(^|\/)(\.github|\.claude|\.codex|\.cursor|\.gemini|\.agents|\.clinerules|\.windsurf|\.roo|\.kiro)\//i,
  /(^|\/)(claude(\.local)?\.md|agents(\.override)?\.md|gemini\.md|\.mcp\.json|\.cursorrules|\.windsurfrules|\.clinerules|codeowners)$/i,
  // what runs by itself when the project is installed or opened, or in the next session (tools.sh)
  /(^|\/)(\.husky|\.devcontainer)\/|(^|\/)\.vscode\/(tasks|launch|settings)\.json$|(^|\/)\.cargo\/config(\.toml)?$/i,
  /(^|\/)(tools\.sh|\.gitmodules|\.npmrc|\.yarnrc(\.yml)?|\.pnpmfile\.c?js|\.pre-commit-config\.ya?ml|\.?lefthook\.ya?ml)$/i,
  // what a check starts by a name the CI does not write: « make test » reads one of these
  /(^|\/)((gnu)?makefile([.-][^/]*)?|[^/]*\.mk|\.?justfile|taskfile(\.dist)?\.ya?ml|rakefile|action\.ya?ml|deno\.jsonc?)$/i,
  // where it is deployed
  /(^|\/)(netlify\.toml|vercel\.json|wrangler\.(toml|jsonc?)|fly\.toml|render\.ya?ml|railway\.(toml|json)|procfile)$/i,
  // what may hold a secret
  /(^|\/)(\.netrc|\.pypirc|\.envrc|\.git-credentials|\.htpasswd|auth\.json|id_(rsa|dsa|ecdsa|ed25519)[^/]*|credentials(\.[a-z]+)?|secrets?\.[a-z]+)$|(^|\/)(\.ssh|\.aws)\//i,
  /(^|\/)\.env(\.[^/]*)?$|\.(pem|key|p8|p12|pfx|jks|keystore|kdbx|tfvars|tfvars\.json|tfstate|tfstate\.backup)$/i,
];
const EXAMPLE = /(^|\/)\.env\.(example|sample|template|dist)$/i;
// their scripts are a CI's too, the rest of them is not: looked at apart
const SCRIPTED = /(^|\/)(package|composer)\.json$/i;
// named by a CI to be read, copied or hashed, never to be run
const READ = /\.(md|markdown|rst|adoc|png|jpe?g|gif|svg|ico|webp|lock)$|(^|\/)(package-lock\.json|npm-shrinkwrap\.json|pnpm-lock\.yaml|go\.(mod|sum)|cargo\.toml|licen[cs]e)$/i;
const RUNS = /\.(sh|bash|zsh|ksh|fish|ps1|psm1|bat|cmd|ya?ml)$/i;
const BUILD = NEVER[4];   // read as the CI is, for what they start

const drives = CI_PATHS.split("\n").filter(Boolean);
const ofCi = (p) => drives.some((d) => p === d || p.startsWith(d + "/"));

// changed: path -> { modes, old, now } of the files that differ
const changed = (a, b) => {
  const parts = git(["diff-tree", "-r", "-z", "--no-renames", a, b]).toString().split("\0"), found = new Map();
  for (let i = 0; i + 1 < parts.length; i += 2) {
    const [was, is, old, now] = parts[i].slice(1).split(" ");
    found.set(parts[i + 1], { modes: [was, is], old, now });
  }
  return found;
};
const contents = (ids) => { // each blob's text, in their order
  const out = ids.length ? git(["cat-file", "--batch"], ids.join("\n") + "\n") : Buffer.alloc(0), texts = [];
  for (let at = 0; texts.length < ids.length;) {
    const end = out.indexOf(10, at), size = Number(out.subarray(at, end).toString().split(" ")[2]);
    if (!Number.isInteger(size)) throw new Error("unreadable");
    texts.push(out.subarray(end + 1, end + 1 + size).toString());
    at = end + size + 2;
  }
  return texts;
};
const scripts = (text) => { const { scripts: s, packageManager } = JSON.parse(text); return JSON.stringify([s, packageManager]); };
const GONE = /^0+$/;
const scriptsOf = (id) => GONE.test(id) ? "[null,null]" : scripts(contents([id])[0]);
const sameScripts = ({ old, now }) => { try { return scriptsOf(old) === scriptsOf(now); } catch { return false; } };

// what texts name: every word that could be a path, in small letters, without its ./ and its last /
const words = (texts) => {
  const found = new Set();
  for (const text of texts) for (const raw of text.toLowerCase().split(/[^a-z0-9_.@+\/-]+/)) {
    for (const w of raw.startsWith("-") ? [raw, raw.slice(2)] : [raw]) { // -fbuild.txt
      const word = w.replace(/^(\.{0,2}\/)+/, "").replace(/[.\/]+$/, "").replace(/\/(\.?\/)+/g, "/");
      if (word) found.add(word);
    }
  }
  return found;
};
const PLAIN = /^[a-z0-9_.@+\/-]+$/;
// names: whether these texts name that file: by its name, whatever its folder; without its extension (node tools/check, python -m tools.check)
const namer = (texts) => {
  const all = words(texts), lasts = new Set([...all].map(base)), whole = texts.join("\n").toLowerCase();
  const paths = new Set([...all].flatMap((w) => [w, w.replace(/\./g, "/")]).filter((w) => w.includes("/")));
  const ends = (p, set) => { for (let q = p; ;) { if (set.has(q)) return true; const at = q.indexOf("/"); if (at < 0) return false; q = q.slice(at + 1); } };
  const actions = texts.flatMap((t) => [...t.matchAll(/uses["']?\s*:\s*["']?\.\/([^\s"'#@]+)/gi)].map((m) => m[1].toLowerCase().replace(/\/+$/, "") + "/"));
  return (path, modes) => {
    const p = path.toLowerCase(), name = base(p), dirs = p.split("/").slice(0, -1).map((_, i, d) => d.slice(0, i + 1).join("/"));
    if (lasts.has(name) || (!PLAIN.test(name) && whole.includes(name))) return true;
    if (/.\./.test(name) && ends(p.replace(/\.[^.\/]+$/, ""), paths)) return true;
    if (actions.some((a) => p.startsWith(a))) return true;
    // a whole folder is named (scripts/*.sh, include: ci/*.yml): what can be started in it
    return (RUNS.test(name) || !name.includes(".") || modes.includes("100755")) && dirs.some((d) => ends(d, all));
  };
};

// what the merge would bring to the project's branch, as git would make it: not what changed since a common ancestor, which can be
// several, and hide an old content that comes back. A conflict ends this with an error, so without a merge.
const result = git(["merge-tree", "--write-tree", FROM, COMMIT]).toString().split("\n")[0];
const work = [...changed(FROM, result)];
if (work.length) {
  const tree = git(["ls-tree", "-r", "-z", "-l", FROM]).toString().split("\0").filter(Boolean).map((l) => {
    const at = l.indexOf("\t"), [mode, kind, id, size] = l.slice(0, at).split(/ +/);
    return { path: l.slice(at + 1), mode, kind, id, size: Number(size) };
  }).filter((f) => f.kind === "blob" && f.size <= LARGE);
  const first = tree.filter((f) => ofCi(f.path) || BUILD.test(f.path)), packages = tree.filter((f) => SCRIPTED.test(f.path));
  const texts = [...contents(first.map((f) => f.id)), ...contents(packages.map((f) => f.id)).map((t) => { try { return scripts(t).replace(/\\["nt]/g, " "); } catch { return t; } })];
  // one step further: what the scripts named there start themselves
  const named = namer(texts), followed = tree.filter((f) => !first.includes(f) && !SCRIPTED.test(f.path) && !READ.test(f.path) && named(f.path, [f.mode]));
  const further = namer([...texts, ...contents(followed.map((f) => f.id))]);
  const held = work.filter(([p, f]) => ofCi(p) || f.modes.includes("160000") || (NEVER.some((n) => n.test(p)) && !EXAMPLE.test(p))
    || (SCRIPTED.test(p) ? !sameScripts(f) : !READ.test(p) && further(p, f.modes)));
  for (const [p] of held) console.log(p.replace(/[^\x20-\x7e]/g, "?"));
}
