// Merges the pull request of a code session's branch, or its merge request on GitLab, when everything says it may. Run by
// session.sh as root, with root's token, once Claude Code asked for it: it neither runs this, nor judges, nor sees the token.
// What the files of the work forbid was looked at before, in root's copy (forge.sh). Here, the forge's word, never the session's:
// the pull request of this very branch and commit, every check of that commit passed and at least one there, no conflict,
// nothing more asked by the repository's own rules. The commit goes with the order: the forge refuses if the branch moved.
// What the project's branch is checked by must have passed here too: a check left out says nothing of the work.
// Environment: forge.js's, and SHA, BASE (the branch it is merged into), GO (1: merge; empty: only say whether it may), CLOSED (a file
// whose presence takes the permission back), OUT (a file: url, commit, branch, reason, for the board). Prints one line. Ends with 0 (merged), 3 (not yet: come back), 4 (no
// check is there), 5 (refused) or 6 (it may).
"use strict";
const fs = require("fs");
const { gitlab, known, repo, call, clip, link, theirs, undraft } = require("./forge.js");
const { read } = require("./checks.js");
const { SHA = "", BASE = "", GO = "", OUT = "", CLOSED = "", BRANCH } = process.env;
const DONE = 0, LATER = 3, NONE = 4, NO = 5, MAY = 6;
const told = { url: "", commit: "", branch: BASE, reason: "" };
const say = (code, words) => {
  if (code !== DONE) told.reason = words;
  if (OUT) fs.writeFileSync(OUT, JSON.stringify(told), { mode: 0o600 });
  console.log(words);
  return code;
};
const later = (code) => code === 429 || code >= 500;
const closed = () => CLOSED !== "" && fs.existsSync(CLOSED);
const TAKEN_BACK = "not merged: this project now leaves merging to the person";
const merged = (sha) => {
  told.commit = clip(sha || SHA, 40);
  return say(DONE, `merged into ${BASE}: ${told.url} (commit ${told.commit.slice(0, 12)}). To undo it: the button Revert of that page`);
};
const branched = encodeURIComponent(BRANCH);
const list = (state) => call("GET", gitlab ? `${repo}/merge_requests?state=${state}&source_branch=${branched}` : `${repo}/pulls?state=${state}&head=${process.env.OWNER}:${branched}`);
const mine = (found, more = () => true) => Array.isArray(found) ? found.find((x) => theirs(x) && (gitlab ? x.target_branch : x.base?.ref) === BASE && more(x)) : null;

// unproved: why the checks that passed are not enough: those the project's branch ran, that did not pass on this commit. { code, names }
const unproved = async (checks) => {
  const [code, there] = await call("GET", `${repo}${gitlab ? "/repository" : ""}/branches/${encodeURIComponent(BASE)}`);
  const sha = gitlab ? there.commit?.id : there.commit?.sha;
  if (code !== 200 || !/^[0-9a-f]{40}$/.test(sha)) return { code: code === 200 ? 502 : code };
  const ran = await read(sha), passed = new Set(checks.passed.map((c) => c.name));
  if (ran.code !== 200 || ran.more) return { code: ran.more ? 413 : ran.code };
  const known = [...ran.passed, ...ran.failed, ...ran.running];
  // nothing ran there to compare with: then nothing may have been left out here
  return { code, names: (known.length ? known : checks.skipped).filter((c) => !passed.has(c.name)) };
};

// objected: why a person's gesture on the page holds it: a review that asks for changes, or a draft they made of it again. { code, why }
const objected = async (x, number) => {
  const [code, all] = await call("GET", gitlab ? `${repo}/merge_requests/${number}/reviewers` : `${repo}/pulls/${number}/reviews?per_page=100`);
  if (code !== 200 || !Array.isArray(all) || all.length >= 100) return { code: code === 200 ? 413 : code };
  const last = new Map(); // of each person, in their order; a comment takes nothing back
  for (const r of all) if (gitlab || r.state !== "COMMENTED") last.set(r.user?.id, String(r.state).toLowerCase());
  if ([...last.values()].some((s) => s === "changes_requested" || s === "requested_changes")) return { code, why: "a review asks for changes: this is for the person" };
  if (x.draft !== true) return { code };
  const [again, said] = gitlab ? await call("GET", `${repo}/merge_requests/${number}/notes?sort=desc&per_page=100`)
    : await call("POST", "/graphql", { query: "query($id: ID!) { node(id: $id) { ... on PullRequest { timelineItems(itemTypes: CONVERT_TO_DRAFT_EVENT) { totalCount } } } }", variables: { id: String(x.node_id) } });
  const times = gitlab ? (Array.isArray(said) ? said.filter((n) => n.system && /as \**draft\**/i.test(n.body)).length : NaN) : said.data?.node?.timelineItems?.totalCount;
  if (again !== 200 || !Number.isInteger(times)) return { code: again === 200 ? 502 : again };
  return { code, why: times ? "somebody made it a draft again: this is for the person" : "" };
};

// What each forge says of whether a request can be merged now: what goes, what is still being worked out; the rest is a no.
const GOES = gitlab ? ["mergeable"] : ["clean", "has_hooks"];
const SOON = gitlab ? ["checking", "unchecked", "preparing", "ci_still_running", "approvals_syncing"] : ["unknown", "unstable"];
const NOES = { dirty: "it conflicts with the branch it goes to: merge that branch into yours first", conflict: "it conflicts with the branch it goes to: merge that branch into yours first",
  behind: "the branch it goes to moved on: merge it into yours first", need_rebase: "the branch it goes to moved on: merge it into yours first",
  blocked: "the repository's own rules ask for something more, a review for instance: this is for the person", not_approved: "the repository asks for an approval: this is for the person" };

(async () => {
  if (!known || !/^[0-9a-f]{40}$/.test(SHA) || !/^[A-Za-z0-9._\/-]+$/.test(BASE) || BASE === BRANCH) return say(NO, "not merged: this forge or this branch is not one that can be merged from here");
  const [c1, open] = await list(gitlab ? "opened" : "open");
  if (later(c1)) return say(LATER, "the forge does not answer");
  const one = mine(open);
  const number = one && (gitlab ? one.iid : one.number);
  if (!Number.isInteger(number)) {
    // merged by an order whose answer was lost, or by a person meanwhile
    const [c, over] = await list(gitlab ? "merged" : "closed");
    if (later(c)) return say(LATER, "the forge does not answer");
    const was = mine(over, (x) => gitlab ? x.sha === SHA : x.head?.sha === SHA && Boolean(x.merged_at));
    if (was) { told.url = clip(link(was), 300); return merged(was.merge_commit_sha); }
  }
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

  const { code: c5, names: left = [] } = await unproved(checks);
  if (c5 !== 200) return say(later(c5) ? LATER : NO, `not merged: the checks of ${BASE} cannot be read, the forge answered ${c5}`);
  if (left.length) return say(NO, `left to the person: these checks of the project did not run or pass on this commit: ${left.slice(0, 10).map((c) => clip(c.name, 60)).join(", ")}`);
  const { code: c6, why } = await objected(x, number);
  if (c6 !== 200) return say(later(c6) ? LATER : NO, `not merged: its reviews cannot be read, the forge answered ${c6}`);
  if (why) return say(NO, "not merged: " + why);

  if (closed()) return say(NO, TAKEN_BACK);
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
  if (closed()) return say(NO, TAKEN_BACK);
  // a merge commit, never a squash: the session goes on with its branch, and one commit undoes it all. Its message is ours: the
  // title of the request, which the session writes, could tell the CI of the project's branch to skip it
  const title = `Merge ${gitlab ? "request !" : "pull request #"}${number} from ${BRANCH}`, text = "Asked by its code session, merged by the fleet once its checks had passed.";
  const [c4, done] = gitlab ? await call("PUT", `${repo}/merge_requests/${number}/merge`, { sha: SHA, squash: false, should_remove_source_branch: false, merge_commit_message: `${title}\n\n${text}` })
    : await call("PUT", `${repo}/pulls/${number}/merge`, { sha: SHA, merge_method: "merge", commit_title: title, commit_message: text });
  if (c4 === 200 && (gitlab ? done.state === "merged" : done.merged === true)) return merged(gitlab ? done.merge_commit_sha : done.sha);
  return say(later(c4) ? LATER : NO, `not merged: the forge answered ${c4}${done.message ? ": " + clip(typeof done.message === "string" ? done.message : JSON.stringify(done.message), 160) : ""}`);
})().then((code) => { process.exitCode = code; }, () => { process.exitCode = say(LATER, "the forge does not answer"); });
