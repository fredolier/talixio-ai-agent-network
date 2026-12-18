// Opens (or finds) the pull request of a code session's branch, on GitHub.
// Run by session.sh as root after the push, with root's token: Claude Code never runs this nor sees the token.
// It never merges, never closes, never pushes: one GET for an open pull request of the branch, one GET for the
// default branch, one POST to open it. Prints one line: "pull request: <url>" or "pull request: not opened (...)".
// Environment: OWNER, REPO, BRANCH, DRAFT (draft|ready), TOKEN_FILE, BRIEF, ANSWER, API.
"use strict";
const fs = require("fs");
const e = process.env;
const call = async (token, method, path, body) => {
  const r = await fetch(e.API + path, {
    method, redirect: "error", signal: AbortSignal.timeout(20000), body: body && JSON.stringify(body),
    headers: { "Authorization": "Bearer " + token, "Accept": "application/vnd.github+json", "User-Agent": "talixio-code", "Content-Type": "application/json" },
  });
  return [r.status, await r.json().catch(() => ({}))];
};
const clip = (s, n) => String(s).replace(/[^\x20-\x7e]/g, "?").slice(0, n);
(async () => {
  if (!/^[A-Za-z0-9_.-]+$/.test(e.OWNER || "") || !/^[A-Za-z0-9_.-]+$/.test(e.REPO || "") || !/^[A-Za-z0-9._\/-]+$/.test(e.BRANCH || "")) {
    return console.log("pull request: not opened (no GitHub repository)");
  }
  const token = fs.readFileSync(e.TOKEN_FILE, "utf8").trim();
  const repo = `/repos/${e.OWNER}/${e.REPO}`;
  const [code, open] = await call(token, "GET", `${repo}/pulls?state=open&head=${e.OWNER}:${encodeURIComponent(e.BRANCH)}`);
  if (code === 200 && Array.isArray(open) && open.length && /^https:\/\//.test(open[0].html_url || "")) {
    return console.log("pull request: " + clip(open[0].html_url, 300));
  }
  const [c2, info] = await call(token, "GET", repo);
  if (c2 !== 200 || !info.default_branch) return console.log(`pull request: not opened (the repository answered ${c2})`);
  if (info.default_branch === e.BRANCH) return console.log("pull request: not opened (the branch is the default branch)");
  let brief = "";
  try { brief = fs.readFileSync(e.BRIEF, "utf8").split("\n").map(l => l.trim()).find(l => l) || ""; } catch {}
  let answer = "";
  try { answer = String(JSON.parse(fs.readFileSync(e.ANSWER, "utf8")).result || ""); } catch {}
  const body = (answer ? answer.slice(0, 6000) + "\n\n" : "") +
    "---\nOpened by a Talixio Agent Network code session (branch `" + e.BRANCH + "`). Review and merge stay a person\u2019s.";
  const title = (brief.replace(/^#+\s*/, "") || e.BRANCH).slice(0, 120);
  const [c3, pr] = await call(token, "POST", `${repo}/pulls`, { title, head: e.BRANCH, base: info.default_branch, body, draft: e.DRAFT === "draft" });
  console.log(c3 === 201 && /^https:\/\//.test(pr.html_url || "")
    ? "pull request: " + clip(pr.html_url, 300)
    : `pull request: not opened (GitHub answered ${c3}${pr.message ? ": " + clip(pr.message, 160) : ""})`);
})().catch(err => console.log("pull request: not opened (" + clip(err.name, 40) + ")"));
