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

// [http code, checks]. A fine-grained GitHub token cannot be given the checks: the workflows say the same, less finely.
const fetched = async () => {
  if (gitlab) {
    const [code, list] = await call("GET", `${repo}/repository/commits/${SHA}/statuses?per_page=100`);
    return [code, Array.isArray(list) ? list.map((x) => ({ name: x.name, state: x.allow_failure && x.status === "failed" ? "neutral" : x.status })) : []];
  }
  const [code, checks] = await call("GET", `${repo}/commits/${SHA}/check-runs?per_page=100`);
  if (code === 200) return [code, (checks.check_runs || []).map(github)];
  const [again, runs] = await call("GET", `${repo}/actions/runs?head_sha=${SHA}&per_page=100`);
  return [again, (runs.workflow_runs || []).map(github)];
};

(async () => {
  if (!known || !/^[0-9a-f]{40}$/.test(SHA)) return 5;
  const of = `checks of the last push (${SHA.slice(0, 7)}): `;
  const [code, checks] = await fetched();
  if (code !== 200) { console.log(`${of}they cannot be read, the forge answered ${code}`); return code >= 500 || code === 429 ? 3 : 5; }
  if (!checks.length) { console.log(`${of}none there`); return 4; }
  const by = { failed: [], running: [], passed: [], skipped: [] };
  for (const c of checks) by[kind(c.state)].push(c);
  console.log(of + Object.entries(by).filter(([, l]) => l.length).map(([k, l]) => `${l.length} ${k}`).join(", "));
  for (const k of ["failed", "running"]) for (const c of by[k].slice(0, SHOWN)) console.log(`${k}: ${clip(c.name, 100)}`);
  return by.running.length ? 3 : 0;
})().then((code) => { process.exitCode = code; }, () => { console.log("checks of the last push: the forge does not answer"); process.exitCode = 3; });
