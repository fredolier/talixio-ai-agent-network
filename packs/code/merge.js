// Merges the pull request of a code session's branch, or its merge request on GitLab, when everything says it may. Run by
// session.sh as root, with root's token, once Claude Code asked for it: it neither runs this, nor judges, nor sees the token.
// What the files of the work forbid was looked at before, in root's copy (forge.sh). Here, the forge's word, never the session's:
// the pull request of this very branch and commit, every check of that commit passed and at least one there, no conflict,
// nothing more asked by the repository's own rules. The commit goes with the order: the forge refuses if the branch moved.
// Environment: forge.js's, and SHA, BASE (the branch it is merged into), GO (1: merge; empty: only say whether it may),
// OUT (a file: url, commit, branch, reason, for the board). Prints one line. Ends with 0 (merged), 3 (not yet: come back), 4 (no
// check is there), 5 (refused) or 6 (it may).
"use strict";
const fs = require("fs");
const { gitlab, known, repo, call, clip, link, theirs, undraft } = require("./forge.js");
const { read } = require("./checks.js");
const { SHA = "", BASE = "", GO = "", OUT = "", BRANCH } = process.env;
const DONE = 0, LATER = 3, NONE = 4, NO = 5, MAY = 6;
const told = { url: "", commit: "", branch: BASE, reason: "" };
const say = (code, words) => {
  if (code !== DONE) told.reason = words;
  if (OUT) fs.writeFileSync(OUT, JSON.stringify(told), { mode: 0o600 });
  console.log(words);
  return code;
};
const later = (code) => code === 429 || code >= 500;

// What each forge says of whether a request can be merged now: what goes, what is still being worked out; the rest is a no.
const GOES = gitlab ? ["mergeable"] : ["clean", "has_hooks"];
const SOON = gitlab ? ["checking", "unchecked", "preparing", "ci_still_running", "approvals_syncing"] : ["unknown", "unstable"];
const NOES = { dirty: "it conflicts with the branch it goes to: merge that branch into yours first", conflict: "it conflicts with the branch it goes to: merge that branch into yours first",
  behind: "the branch it goes to moved on: merge it into yours first", need_rebase: "the branch it goes to moved on: merge it into yours first",
  blocked: "the repository's own rules ask for something more, a review for instance: this is for the person", not_approved: "the repository asks for an approval: this is for the person" };

(async () => {
  if (!known || !/^[0-9a-f]{40}$/.test(SHA) || !/^[A-Za-z0-9._\/-]+$/.test(BASE) || BASE === BRANCH) return say(NO, "not merged: this forge or this branch is not one that can be merged from here");
  const [c1, open] = await call("GET", gitlab ? `${repo}/merge_requests?state=opened&source_branch=${encodeURIComponent(BRANCH)}` : `${repo}/pulls?state=open&head=${process.env.OWNER}:${encodeURIComponent(BRANCH)}`);
  if (later(c1)) return say(LATER, "the forge does not answer");
  const one = Array.isArray(open) ? open.find((x) => theirs(x) && (gitlab ? x.target_branch : x.base?.ref) === BASE) : null;
  const number = one && (gitlab ? one.iid : one.number);
  if (!Number.isInteger(number)) return say(NO, "not merged: the branch has no open pull request towards " + BASE);
  told.url = clip(link(one), 300);
  const [c2, x] = await call("GET", gitlab ? `${repo}/merge_requests/${number}` : `${repo}/pulls/${number}`);
  if (c2 !== 200) return say(later(c2) ? LATER : NO, `not merged: the forge answered ${c2}`);
  if ((gitlab ? x.sha : x.head?.sha) !== SHA) return say(NO, "not merged: the branch moved since it was asked");

  const checks = await read(SHA);
  if (checks.code !== 200) return say(later(checks.code) ? LATER : NO, `not merged: its checks cannot be read, the forge answered ${checks.code}`);
  const names = (kind) => checks[kind].slice(0, 10).map((c) => clip(c.name, 60)).join(", ");
  if (checks.failed.length) return say(NO, "not merged: checks failed: " + names("failed"));
  if (checks.running.length) return say(LATER, "its checks still run: " + names("running"));
  if (!checks.passed.length) return say(NONE, "not merged: no check passed on this commit, and nothing is merged unchecked");
  if (checks.more) return say(NO, "not merged: it has more checks than can be read here");
  // GitLab's own word on the pipeline: the list above does not say that one failed to start
  if (gitlab && x.head_pipeline?.status !== "success") return ["failed", "canceled", "skipped"].includes(x.head_pipeline?.status) ? say(NO, `not merged: its pipeline is ${x.head_pipeline.status}`) : say(LATER, "its pipeline is not over");

  if (x.draft === true) {
    if (GO !== "1") return say(MAY, "it may be merged");
    const [c3, a] = await undraft(x, number);
    // taken out of draft, checks of its own may start: looked at again before anything else
    return c3 === 200 && !a.errors ? say(LATER, "it is no longer a draft") : say(NO, "not merged: the forge did not take it out of draft");
  }
  const state = String(gitlab ? x.detailed_merge_status : x.mergeable_state);
  if (SOON.includes(state)) return say(LATER, "the forge says: " + clip(state, 40));
  if (!GOES.includes(state)) return say(NO, "not merged: " + (NOES[state] || "the forge says " + clip(state, 40)));
  if (GO !== "1") return say(MAY, "it may be merged");
  // a merge commit, never a squash: the session goes on with its branch, and one commit undoes it all
  const [c4, done] = gitlab ? await call("PUT", `${repo}/merge_requests/${number}/merge`, { sha: SHA, squash: false, should_remove_source_branch: false })
    : await call("PUT", `${repo}/pulls/${number}/merge`, { sha: SHA, merge_method: "merge" });
  const merged = gitlab ? done.state === "merged" : done.merged === true;
  if (c4 !== 200 || !merged) return say(NO, `not merged: the forge answered ${c4}${done.message ? ": " + clip(typeof done.message === "string" ? done.message : JSON.stringify(done.message), 160) : ""}`);
  told.commit = clip((gitlab ? done.merge_commit_sha : done.sha) || SHA, 40);
  return say(DONE, `merged into ${BASE}: ${told.url} (commit ${told.commit.slice(0, 12)}). To undo it: the button Revert of that page`);
})().then((code) => { process.exitCode = code; }, () => { process.exitCode = say(LATER, "the forge does not answer"); });
