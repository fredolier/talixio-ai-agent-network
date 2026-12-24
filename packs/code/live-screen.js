// Reads the screen of a live session (standard input) and keeps two things of it: the session's address at claude.ai,
// printed once, and the last lines, as plain text, for the day the session fails to start. Run by the session script.
// node live-screen.js <brief file> <file for the last lines>
'use strict';
const fs = require('fs');

const [briefFile, lastFile] = process.argv.slice(2);
const KEPT = 20000; // enough for the last full screen, colours included
const LAST = 1500;
const brief = fs.readFileSync(briefFile, 'utf8'); // shown on the screen too: an address written there is not the session's
let seen = '', found = false;

process.stdin.setEncoding('latin1');
process.stdin.on('data', (chunk) => {
  seen = (seen + chunk).slice(-KEPT);
  if (found) return;
  for (const [address] of seen.matchAll(/https:\/\/claude\.ai\/code\/[A-Za-z0-9_-]{8,80}(?=[^A-Za-z0-9_-])/g)) {
    if (brief.includes(address)) continue;
    found = true;
    console.log('[talixio-code] talk to it: ' + address);
    break;
  }
});
process.stdin.on('end', () => {
  const text = seen
    .replace(/\x1b\][^\x07\x1b]*(\x07|\x1b\\)/g, '')
    .replace(/\x1b\[[0-?]*[ -/]*[@-~]/g, ' ')
    .replace(/[^\x20-\x7e\n]/g, ' ')
    .split('\n').map((l) => l.replace(/ +/g, ' ').trim()).filter(Boolean).join('\n');
  fs.writeFileSync(lastFile, text.slice(-LAST) + '\n');
});
