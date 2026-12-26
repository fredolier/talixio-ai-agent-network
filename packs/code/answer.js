// Reads what Claude Code answered at the end of a turn and splits it for the session script, which never parses it itself.
// node answer.js <claude.json> <folder>   writes there: head (how the turn went, one line), text (the answer),
// question (what it asks the person, empty when it asks nothing), session (its id, to go on with it).
'use strict';
const fs = require('fs'), path = require('path');

const [answerFile, folder] = process.argv.slice(2);
const TEXT_MAX = 12000;
const ASKS = /^[*_#>\s-]*QUESTION[*_]*\s*:[*_]*\s*/;   // the line the session's rules ask for

let head = 'claude: no readable answer', text = '', question = '', session = '';
try {
  const r = JSON.parse(fs.readFileSync(answerFile, 'utf8'));
  head = `claude: ${r.is_error ? 'error' : 'done'}, ${r.num_turns ?? '?'} turns, ${Math.round((r.duration_ms ?? 0) / 60000)} min, cost equivalent ${r.total_cost_usd ?? '?'} USD`;
  const whole = String(r.result ?? ''), cut = whole.length - TEXT_MAX;
  const lines = whole.slice(-TEXT_MAX).split('\n');
  if (cut > 0) lines.unshift(`[the first ${cut} characters of this answer are cut: ask for a shorter one]`);
  const at = r.is_error ? -1 : lines.findLastIndex((l) => ASKS.test(l));
  if (at >= 0) {
    lines[at] = lines[at].replace(ASKS, '');
    question = lines.slice(at).join('\n').trim();
  }
  text = lines.join('\n').trim();
  if (/^[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}$/.test(r.session_id)) session = r.session_id;
} catch { /* said in head */ }
for (const [name, value] of Object.entries({ head, text, question, session })) fs.writeFileSync(path.join(folder, `answer-${name}`), value + (value ? '\n' : ''));
