// Opens (or finds) the pull request of a code session's branch: on GitHub, or a merge request on GitLab (forge.js).
// Run by session.sh as root after the push, with root's token: Claude Code never runs this nor sees the token.
// It never merges, never closes, never pushes. Its title and text are the ones the session wrote (TEXT), applied again when they
// change, as long as nobody else touched them. Prints one line: "pull request: <url>" or "pull request: not opened (...)".
// Environment: forge.js's, and DRAFT (draft|ready), BRIEF, ANSWER, TEXT (a title, then the text; empty: none written),
// SUBJECT (a title for want of one). BASE: the branch it asks to be merged into, empty: the default branch.
"use strict";
const fs = require("fs"), crypto = require("crypto");
const { gitlab, known, repo, call, clip, harmless } = require("./forge.js");
const e = process.env;
const TITLE_MAX = 120, TEXT_MAX = 16000, ANSWER_MAX = 6000;
const CLIENT_RULE = "This repository belongs to a client of the operator.";
const DRAFT = /^\s*(?:(?:(?:draft|wip):|\[(?:draft|wip)\]|\(draft\))\s*)+/i;   // on GitLab the title says it: only the operator's rule may
const link = (x) => (gitlab ? x.web_url : x.html_url) || "";
const read = (f) => { try { return fs.readFileSync(f, "utf8"); } catch { return ""; } };
const heading = (s) => harmless(s.replace(/^#+\s*/, "")).replace(DRAFT, "").trim().slice(0, TITLE_MAX);

// The end of a text root wrote holds the print of the title and the text: another print, and a person changed them since.
const FOOT = "---\nOpened by a Talixio Agent Network code session (branch `" + e.BRANCH + "`). Review and merge stay a person\u2019s.";
const MARK = /\n*<!-- talixio-fleet ([0-9a-f]{64}) -->\s*$/;
const plain = (s) => String(s || "").replace(/\r\n?/g, "\n").trim();
const print = (title, text) => crypto.createHash("sha256").update(plain(title) + "\n" + plain(text)).digest("hex");
const signed = (title, words) => {
  const text = (words ? words + "\n\n" : "") + FOOT;
  return `${text}\n\n<!-- talixio-fleet ${print(title, text)} -->`;
};

// What the session wrote: its first line is the title, the rest the text; null without a title.
const written = () => {
  const [first, ...rest] = read(e.TEXT).trim().split("\n"), title = heading(first);
  return title ? { title, words: harmless(rest.join("\n")).trim().slice(0, TEXT_MAX) } : null;
};

// The words of an open pull request, changed when the session wrote others and the ones there are still root's.
const change = async (x, own) => {
  const shown = "pull request: " + clip(link(x), 300);
  const mine = gitlab ? x.source_branch === e.BRANCH && x.source_project_id === x.target_project_id
    : x.head?.ref === e.BRANCH && String(x.head?.repo?.full_name).toLowerCase() === `${e.OWNER}/${e.REPO}`.toLowerCase();
  const number = gitlab ? x.iid : x.number;
  if (!own || !mine || !Number.isInteger(number)) return shown;
  const text = plain(gitlab ? x.description : x.body), mark = MARK.exec(text);
  const title = gitlab ? String(x.title).replace(DRAFT, "") : String(x.title);
  if (!mark || print(title, text.replace(MARK, "")) !== mark[1]) return shown + " (its title and text stay as they are: a person may have written them)";
  const next = signed(own.title, own.words);
  if (plain(next) === text) return shown;
  const [code] = gitlab
    ? await call("PUT", `${repo}/merge_requests/${number}`, { title: (x.draft === true ? "Draft: " : "") + own.title, description: next })
    : await call("PATCH", `${repo}/pulls/${number}`, { title: own.title, body: next });
  return shown + (code === 200 ? " (its title and text were changed)" : ` (its title and text could not be changed: the forge answered ${code})`);
};

(async () => {
  if (!known) return console.log("pull request: not opened (no repository on this forge)");
  const own = written();
  const [code, open] = await call("GET", gitlab ? `${repo}/merge_requests?state=opened&source_branch=${encodeURIComponent(e.BRANCH)}`
    : `${repo}/pulls?state=open&head=${e.OWNER}:${encodeURIComponent(e.BRANCH)}`);
  if (code === 200 && Array.isArray(open) && open.length && /^https:\/\//.test(link(open[0]))) return console.log(await change(open[0], own));
  const [c2, info] = await call("GET", repo);
  if (c2 !== 200 || !info.default_branch) return console.log(`pull request: not opened (the repository answered ${c2})`);
  if (info.default_branch === e.BRANCH) return console.log("pull request: not opened (the branch is the default branch)");
  const base = e.BASE || info.default_branch;
  if (base === e.BRANCH) return console.log("pull request: not opened (the branch is the one to merge into)");
  // what was asked and answered is only for those who can already read the repository
  const closed = gitlab ? info.visibility === "private" : info.private === true;
  const asked = closed ? read(e.BRIEF).split("\n").map((l) => l.trim()).find((l) => l && !l.startsWith(CLIENT_RULE)) || "" : "";
  let answer = "";
  if (closed) try { answer = String(JSON.parse(read(e.ANSWER)).result || ""); } catch { /* none */ }
  const title = own?.title || heading(e.SUBJECT || "") || heading(asked) || e.BRANCH.slice(0, TITLE_MAX);
  const body = signed(title, own ? own.words : harmless(answer.slice(0, ANSWER_MAX)));
  const [c3, pr] = await call("POST", gitlab ? `${repo}/merge_requests` : `${repo}/pulls`, gitlab
    ? { title: (e.DRAFT === "draft" ? "Draft: " : "") + title, source_branch: e.BRANCH, target_branch: base, description: body, remove_source_branch: false }
    : { title, head: e.BRANCH, base, body, draft: e.DRAFT === "draft" });
  const why = pr.message ? (typeof pr.message === "string" ? pr.message : JSON.stringify(pr.message)) : "";
  console.log(c3 === 201 && /^https:\/\//.test(link(pr))
    ? "pull request: " + clip(link(pr), 300)
    : `pull request: not opened (${gitlab ? "GitLab" : "GitHub"} answered ${c3}${why ? ": " + clip(why, 160) : ""})`);
})().catch((err) => console.log("pull request: not opened (" + clip(err.name, 40) + ")"));
