// Says how the checks (CI) of a pushed commit go, for a session that cannot ask the forge itself. Run by session.sh as root,
// with root's token. It only reads, and brings back names and results, never a log: a log holds what any program printed.
// Environment: forge.js's, and SHA. Prints a line that counts them, then one line for each that failed or still runs.
// Ends with 0 (all over), 3 (some still run), 4 (none there) or 5 (they cannot be read).
"use strict";
const { gitlab, known, repo, call, clip } = require("./forge.js");
const SHA = process.env.SHA || "";
const SHOWN = 40;
const PASSED = ["success"], ASIDE = ["skipped", "neutral", "manual", "stale"], RUNS = ["queued", "in_progress", "waiting", "requested", "pending", "running", "created", "preparing", "scheduled", "waiting_for_resource"];
const kind = (state) => PASSED.includes(state) ? "passed" : ASIDE.includes(state) ? "skipped" : RUNS.includes(state) ? "running" : "failed";
const github = (x) => ({ name: x.name, state: x.status === "completed" ? x.conclusion : x.status });

// { code, checks, more }. A fine-grained GitHub token cannot be given the checks: the workflows say the same, less finely.
const fetched = async (sha) => {
  if (gitlab) {
    const [code, list] = await call("GET", `${repo}/repository/commits/${sha}/statuses?per_page=100`);
    const checks = Array.isArray(list) ? list.map((x) => ({ name: x.name, state: x.allow_failure && x.status === "failed" ? "neutral" : x.status })) : [];
    return { code, checks, more: checks.length >= 100 };
  }
  const [code, checks] = await call("GET", `${repo}/commits/${sha}/check-runs?per_page=100`);
  if (code === 200) return { code, checks: (checks.check_runs || []).map(github), more: checks.total_count > 100 };
  const [again, runs] = await call("GET", `${repo}/actions/runs?head_sha=${sha}&per_page=100`);
  return { code: again, checks: (runs.workflow_runs || []).map(github), more: runs.total_count > 100 };
};

// read: the checks of a commit by kind, and `code`, what the forge answered (merge.js asks this too)
const read = async (sha) => {
  const { code, checks, more } = await fetched(sha), by = { failed: [], running: [], passed: [], skipped: [] };
  for (const c of checks) by[kind(c.state)].push(c);
  return { code, more, ...by };
};
module.exports = { read };

if (require.main === module) (async () => {
  if (!known || !/^[0-9a-f]{40}$/.test(SHA)) return 5;
  const of = `checks of the last push (${SHA.slice(0, 7)}): `;
  const { code, more, ...by } = await read(SHA);
  if (code !== 200) { console.log(`${of}they cannot be read, the forge answered ${code}`); return code >= 500 || code === 429 ? 3 : 5; }
  const there = Object.entries(by).filter(([, l]) => l.length);
  if (!there.length) { console.log(`${of}none there`); return 4; }
  console.log(of + there.map(([k, l]) => `${l.length} ${k}`).join(", ") + (more ? ", among the first 100" : ""));
  for (const k of ["failed", "running"]) for (const c of by[k].slice(0, SHOWN)) console.log(`${k}: ${clip(c.name, 100)}`);
  return by.running.length ? 3 : 0;
})().then((code) => { process.exitCode = code; }, () => { console.log("checks of the last push: the forge does not answer"); process.exitCode = 3; });
