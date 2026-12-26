// What a code session says to the assistant's agent board and hears from it. Run by the session script, as root: the
// board's token is in a file only root reads, and Claude Code never sees it. A board that does not answer changes
// nothing to the session. Everything Claude Code wrote is data here: parsed, cut, passed on, never run.
//
//   node board.js event <kind> [text file] [question file] [merge file]   tells the board; prints "<sequence number> [stop]"
//                                                            the merge file is what merge.js wrote: its url, commit, branch, reason
//                                                            PreToolUse: the text file is what Claude Code gives its hook
//   node board.js cost <claude.json>                         what the session cost, for the plan's week
//   node board.js wait <sequence number> <seconds> <file>    waits for a reply and writes it to the file;
//                                                            exit 0: a reply, 1: none in time, 3: the board waits no more
//                                                            (stopped or forgotten there), 4: it refuses to answer
//   node board.js follow <claude.json> <stop file>           reads Claude Code's stream-json on standard input: keeps its
//                                                            final answer, shows what it is doing, notes a stop asked there
// Environment: BOARD_URL (empty: no board), BOARD_AUTH (file), SID (session), WHERE (its folder on the board).
'use strict';
const fs = require('fs');

const { BOARD_URL = '', BOARD_AUTH = '', SID = '', WHERE = '' } = process.env;
const TEXT_MAX = 8000;          // what the board keeps of a message
const QUESTION_MAX = 500;
const DETAIL_MAX = 300;
const LINE_MAX = 8000000;       // one line of the stream; a longer one is skipped
const POLL_MS = Number(process.env.TALIXIO_CODE_POLL_MS) || 5000;
const DOING_MS = 3 * POLL_MS;   // between two « doing now », which also ask whether a stop was requested
const SHOWN = ['command', 'file_path', 'url', 'path', 'pattern', 'query'];   // of a tool's input: never a file's content

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const read = (file, max) => { try { return fs.readFileSync(file, 'utf8').slice(0, max); } catch { return ''; } };

async function call(path, body) {
  if (!BOARD_URL) return null;
  try {
    const r = await fetch(BOARD_URL + path, {
      method: body ? 'POST' : 'GET', redirect: 'error', signal: AbortSignal.timeout(15000),
      headers: { Authorization: read(BOARD_AUTH, 400), 'X-Talixio-Machine': 'fleet', ...(body ? { 'Content-Type': 'application/json' } : {}) },
      ...(body ? { body: JSON.stringify(body) } : {}),
    });
    return { status: r.status, text: await r.text() };
  } catch { return null; }
}

async function event(kind, more = {}) {
  const r = await call('/api/agents/hook?agent=fleet', { session_id: SID, hook_event_name: kind, cwd: WHERE, agent: 'fleet', ...more });
  try { return (r && r.status === 200 && JSON.parse(r.text)) || {}; } catch { return {}; }
}

const UNKNOWN = { tool_name: 'Claude Code', tool_input: { query: '…' } };   // at work, without knowing on what
/** What a tool is doing, without the content it writes: of a command, its first line, since a file's text may follow. */
function shown(name, given) {
  const input = given && typeof given === 'object' ? given : {};
  const key = SHOWN.find((k) => typeof input[k] === 'string');
  return { tool_name: String(name || '').slice(0, 60), tool_input: key ? { [key]: input[key].trim().split('\n', 1)[0].slice(0, DETAIL_MAX) } : {} };
}
function noted(file) {
  try { const j = JSON.parse(fs.readFileSync(file, 'utf8')); return j.tool_name ? shown(j.tool_name, j.tool_input) : UNKNOWN; } catch { return UNKNOWN; }
}
const TEXT_FIELD = { UserPromptSubmit: 'prompt', Stop: 'last_assistant_message', Notification: 'message' };

async function tell(kind, textFile, questionFile, mergeFile) {
  const more = kind === 'PreToolUse' ? { ...noted(textFile) } : {};
  if (textFile && TEXT_FIELD[kind]) more[TEXT_FIELD[kind]] = read(textFile, TEXT_MAX);
  const question = questionFile ? read(questionFile, QUESTION_MAX).trim() : '';
  if (question) more.question = question;
  if (mergeFile) try {
    more.merge = JSON.parse(read(mergeFile, TEXT_MAX));
    more.notification_type = more.merge.commit ? 'merged' : 'merge_refused';
  } catch { /* the text says it */ }
  const r = await event(kind, more);
  if (Number.isInteger(r.seq)) console.log(r.seq + (r.stop === true ? ' stop' : ''));
}

async function cost(file) {
  let r; try { r = JSON.parse(fs.readFileSync(file, 'utf8')); } catch { return; }
  const usd = Number(r.total_cost_usd), ms = Math.round(Number(r.duration_ms));
  if (!Number.isFinite(usd) || usd < 0) return;
  await call('/api/agents/usage', { agent: 'fleet', session: SID, cost: usd, duration_ms: Number.isFinite(ms) && ms > 0 ? ms : 0 });
}

async function wait(seq, seconds, file) {
  const end = Date.now() + seconds * 1000;
  for (;;) {
    const r = await call(`/api/agents/wait?agent=fleet&for=reply&session=${encodeURIComponent(SID)}&seq=${encodeURIComponent(seq)}`);
    if (r && r.status === 200 && r.text.trim()) { fs.writeFileSync(file, r.text.slice(0, 4 * TEXT_MAX), { mode: 0o600 }); return 0; }
    if (r && r.status !== 204 && r.status !== 200 && r.status < 500) return r.status === 410 ? 3 : 4; // 410: moved on or stopped there; 401, 403: not ours
    if (Date.now() + POLL_MS > end) return 1;
    await sleep(POLL_MS);
  }
}

async function follow(answerFile, stopFile) {
  let doing = UNKNOWN, before = 0, over = false, stopped = false, telling = null;
  try { // the turn before: its answer is not this one's, should this one end without any
    const last = JSON.parse(fs.readFileSync(answerFile, 'utf8'));
    before = Number(last.duration_ms) || 0;
    fs.writeFileSync(answerFile, JSON.stringify({ ...last, is_error: true, result: '' }));
  } catch { /* the first turn */ }
  const line = (text) => {
    let j; try { j = JSON.parse(text); } catch { return; }
    if (!j || typeof j !== 'object') return;
    if (j.type === 'result') { // a resumed session's cost counts its earlier turns, its duration does not
      j.duration_ms = (Number(j.duration_ms) || 0) + before;
      fs.writeFileSync(answerFile, JSON.stringify(j)); over = true;
      return;
    }
    const parts = j.type === 'assistant' && j.message && Array.isArray(j.message.content) ? j.message.content : [];
    for (const p of parts) {
      if (!p || p.type !== 'tool_use') continue;
      doing = shown(p.name, p.input);
    }
  };
  const beat = async () => {
    while (!over && !stopped) {
      await sleep(DOING_MS);
      if (over) return;
      telling = event('PreToolUse', doing);
      if ((await telling).stop === true) { stopped = true; fs.writeFileSync(stopFile, ''); }
    }
  };
  if (BOARD_URL) beat();
  let rest = '', skipping = false;
  process.stdin.setEncoding('utf8');
  for await (const chunk of process.stdin) {
    const lines = (rest + chunk).split('\n');
    rest = lines.pop();
    for (const l of lines) { if (!skipping) line(l); skipping = false; }
    if (rest.length > LINE_MAX) { rest = ''; skipping = true; }
  }
  if (rest && !skipping) line(rest);
  over = true;
  await telling; // the board hears « doing » before the end of the turn, never after
}

const [mode, ...args] = process.argv.slice(2);
const run = { event: () => tell(...args), cost: () => cost(...args), wait: () => wait(args[0], Number(args[1]) || 0, args[2]), follow: () => follow(...args) }[mode];
Promise.resolve(run ? run() : 2).then((code) => process.exit(code || 0), () => process.exit(1));
