// The forge of a code session's repository, GitHub or GitLab, for what root asks it (open-pr.js, checks.js): where the
// repository is, one call with root's token, and what makes a text written by the session harmless there. Claude Code
// never runs this nor sees the token.
// Environment: FORGE (github|gitlab), OWNER and REPO (GitHub) or PROJECT (GitLab, group/…/name), BRANCH, TOKEN_FILE, API.
"use strict";
const fs = require("fs");
const e = process.env;
const gitlab = e.FORGE === "gitlab";
const part = /^[A-Za-z0-9_.-]+$/, name = (p) => part.test(p) && p !== "." && p !== "..";
const known = (gitlab ? (e.PROJECT || "").split("/").every(name) && (e.PROJECT || "").includes("/")
  : name(e.OWNER || "") && name(e.REPO || "")) && /^[A-Za-z0-9._\/-]+$/.test(e.BRANCH || "");
const repo = gitlab ? `/projects/${encodeURIComponent(e.PROJECT)}` : `/repos/${e.OWNER}/${e.REPO}`;

let token = "";
const call = async (method, path, body) => {
  token = token || fs.readFileSync(e.TOKEN_FILE, "utf8").trim();
  const r = await fetch(e.API + path, {
    method, redirect: "error", signal: AbortSignal.timeout(20000), body: body && JSON.stringify(body),
    headers: { "Authorization": "Bearer " + token, "Accept": gitlab ? "application/json" : "application/vnd.github+json", "User-Agent": "talixio-code", "Content-Type": "application/json" },
  });
  return [r.status, await r.json().catch(() => ({}))];
};
// what the forge answered, on one line, without the token whatever it says
const clip = (s, n) => (token ? String(s).split(token).join("***") : String(s)).replace(/[^\x20-\x7e]/g, "?").slice(0, n);

// harmless: a text of the session, published under root's token, must do nothing by itself there: call nobody (@name), run no
// GitLab command (/merge at the start of a line), close no ticket at the merge, load no image nor HTML. A character without
// width cuts what would act; the reader sees the same words. Those already there, and the ones that turn a text around, go.
const CUT = "\u200b";
const CLOSES = /\b(c)(los(?:e[sd]?|ing))\b|\b(f)(ix(?:e[sd]|ing)?)\b|\b(r)(esolv(?:e[sd]?|ing))\b|\b(i)(mplement(?:s|ed|ing)?)\b/gi;
const TICKET = /#\d|https?:\/\/|\b[A-Z][A-Z0-9_]*-\d/i;
const harmless = (s) => String(s).replace(/\r\n?/g, "\n")
  .replace(/[\x00-\x08\x0b-\x1f\x7f-\x9f\u200b-\u200f\u2028-\u202e\u2060-\u2069\ufeff]/g, "")
  .replace(CLOSES, (word, ...at) => TICKET.test(at.at(-1).slice(at.at(-2), at.at(-2) + 100)) ? word[0] + CUT + word.slice(1) : word)
  .replace(/^([ \t]*)\/(?=[a-z])/gim, `$1${CUT}/`)
  .replace(/@(?=[\w-])/g, `@${CUT}`).replace(/!(?=\[)/g, `!${CUT}`).replace(/<(?=[a-z\/!?])/gi, `<${CUT}`)
  .replace(/&(?=#|\w+;)/g, `&${CUT}`);

module.exports = { gitlab, known, repo, call, clip, harmless };
