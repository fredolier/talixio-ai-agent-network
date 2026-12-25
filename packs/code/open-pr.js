// Opens (or finds) the pull request of a code session's branch: on GitHub, or a merge request on GitLab (FORGE=gitlab).
// Run by session.sh as root after the push, with root's token: Claude Code never runs this nor sees the token.
// It never merges, never closes, never pushes: one GET for an open pull request of the branch, one GET for the
// default branch and whether it is private, one POST to open it. Prints one line: "pull request: <url>" or "pull request: not opened (...)".
// Environment: FORGE (github|gitlab), OWNER and REPO (GitHub) or PROJECT (GitLab, group/…/name), BRANCH,
// DRAFT (draft|ready), TOKEN_FILE, BRIEF, ANSWER, API.
// BASE: the branch it asks to be merged into, empty: the default branch.
"use strict";
const fs = require("fs");
const e = process.env;
const gitlab = e.FORGE === "gitlab";
const call = async (token, method, path, body) => {
  const r = await fetch(e.API + path, {
    method, redirect: "error", signal: AbortSignal.timeout(20000), body: body && JSON.stringify(body),
    headers: { "Authorization": "Bearer " + token, "Accept": gitlab ? "application/json" : "application/vnd.github+json", "User-Agent": "talixio-code", "Content-Type": "application/json" },
  });
  return [r.status, await r.json().catch(() => ({}))];
};
const clip = (s, n) => String(s).replace(/[^\x20-\x7e]/g, "?").slice(0, n);
const CLIENT_RULE = "This repository belongs to a client of the operator.";
(async () => {
  const part = /^[A-Za-z0-9_.-]+$/, name = { test: p => part.test(p) && p !== "." && p !== ".." };
  const where = gitlab ? (e.PROJECT || "").split("/").every(p => name.test(p)) && (e.PROJECT || "").includes("/")
    : name.test(e.OWNER || "") && name.test(e.REPO || "");
  if (!where || !/^[A-Za-z0-9._\/-]+$/.test(e.BRANCH || "")) return console.log("pull request: not opened (no repository on this forge)");
  const token = fs.readFileSync(e.TOKEN_FILE, "utf8").trim();
  const repo = gitlab ? `/projects/${encodeURIComponent(e.PROJECT)}` : `/repos/${e.OWNER}/${e.REPO}`;
  const link = x => (gitlab ? x.web_url : x.html_url) || "";
  const [code, open] = await call(token, "GET", gitlab ? `${repo}/merge_requests?state=opened&source_branch=${encodeURIComponent(e.BRANCH)}`
    : `${repo}/pulls?state=open&head=${e.OWNER}:${encodeURIComponent(e.BRANCH)}`);
  if (code === 200 && Array.isArray(open) && open.length && /^https:\/\//.test(link(open[0]))) {
    return console.log("pull request: " + clip(link(open[0]), 300));
  }
  const [c2, info] = await call(token, "GET", repo);
  if (c2 !== 200 || !info.default_branch) return console.log(`pull request: not opened (the repository answered ${c2})`);
  if (info.default_branch === e.BRANCH) return console.log("pull request: not opened (the branch is the default branch)");
  const base = e.BASE || info.default_branch;
  if (base === e.BRANCH) return console.log("pull request: not opened (the branch is the one to merge into)");
  // what was asked and answered is only for those who can already read the repository
  const closed = gitlab ? info.visibility === "private" : info.private === true;
  let brief = "";
  if (closed) try { brief = fs.readFileSync(e.BRIEF, "utf8").split("\n").map(l => l.trim()).find(l => l && !l.startsWith(CLIENT_RULE)) || ""; } catch {}
  let answer = "";
  if (closed) try { answer = String(JSON.parse(fs.readFileSync(e.ANSWER, "utf8")).result || ""); } catch {}
  const body = (answer ? answer.slice(0, 6000) + "\n\n" : "") +
    "---\nOpened by a Talixio Agent Network code session (branch `" + e.BRANCH + "`). Review and merge stay a person\u2019s.";
  const title = (brief.replace(/^#+\s*/, "") || e.BRANCH).slice(0, 120);
  const [c3, pr] = await call(token, "POST", gitlab ? `${repo}/merge_requests` : `${repo}/pulls`, gitlab
    ? { title: (e.DRAFT === "draft" ? "Draft: " : "") + title, source_branch: e.BRANCH, target_branch: base, description: body, remove_source_branch: false }
    : { title, head: e.BRANCH, base, body, draft: e.DRAFT === "draft" });
  const why = pr.message ? (typeof pr.message === "string" ? pr.message : JSON.stringify(pr.message)) : "";
  console.log(c3 === 201 && /^https:\/\//.test(link(pr))
    ? "pull request: " + clip(link(pr), 300)
    : `pull request: not opened (${gitlab ? "GitLab" : "GitHub"} answered ${c3}${why ? ": " + clip(why, 160) : ""})`);
})().catch(err => console.log("pull request: not opened (" + clip(err.name, 40) + ")"));
