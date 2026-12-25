// What one session leaves in the sign-in volume must not reach the next one: a hook, an MCP server or a
// transcript written there by a misled session would run, or be read, in the following session of the project.
// Keeps the sign-in, and what the person accepted by hand (plain flags, never a list, a command or a key); removes the rest. Run as Claude Code's account, before it.
// node live-login.js <configuration folder> <work folder> <sign-in folder> [keep]
// The sign-in is in a folder of its own, which every live session shares: the person's plain answers come from there.
// `keep`, for a companion: its last conversation (the one named in .companion) and its notes on this work folder stay too, as
// plain text files, nothing else.
'use strict';
const fs = require('fs');
const path = require('path');

const [dir, work, signIn, keep] = process.argv.slice(2);
const STATE = '.claude.json', SETTINGS = 'settings.json', COMPANION = '.companion';
const ACCOUNT = 'oauthAccount', TEXTS = ['theme', 'userID', 'installMethod', 'lastOnboardingVersion', 'firstStartTime'];

const read = (name) => {
  try {
    const value = JSON.parse(fs.readFileSync(path.join(signIn, name), 'utf8'));
    return value && typeof value === 'object' && !Array.isArray(value) ? value : {};
  } catch (e) {
    return {};
  }
};

const kept = read(STATE), state = {};
for (const [key, value] of Object.entries(kept)) {
  if (key === ACCOUNT ? value && typeof value === 'object' : ['boolean', 'number'].includes(typeof value) || TEXTS.includes(key)) state[key] = value;
}
const trusted = kept.projects && kept.projects[work] && kept.projects[work].hasTrustDialogAccepted === true;
state.projects = trusted ? { [work]: { hasTrustDialogAccepted: true } } : {};
const old = read(SETTINGS), settings = {};
for (const key of ['skipDangerousModePermissionPrompt', 'theme']) if (key in old) settings[key] = old[key];

// Claude Code's folder for a work folder: conversations (<id>.jsonl) at its root, notes (*.md) under memory/
const TALKS = path.join('projects', work.replace(/[^A-Za-z0-9]/g, '-')), NOTES = path.join(TALKS, 'memory');
const plain = (name) => { try { return fs.lstatSync(path.join(dir, name)).isFile(); } catch { return false; } };
const talk = keep === 'keep' && plain(COMPANION) ? fs.readFileSync(path.join(dir, COMPANION), 'utf8').trim() : '';
const keptFile = (file) => (talk && file === path.join(TALKS, talk + '.jsonl')) || (file.startsWith(NOTES + path.sep) && file.endsWith('.md'));
const keptFolder = (file) => file === 'projects' || file === TALKS || file === NOTES || file.startsWith(NOTES + path.sep);
const clean = (folder) => {
  for (const name of fs.readdirSync(path.join(dir, folder))) {
    const file = path.join(folder, name), stat = fs.lstatSync(path.join(dir, file));
    if (stat.isDirectory() && keptFolder(file)) clean(file);
    else if (!stat.isFile() || !keptFile(file)) fs.rmSync(path.join(dir, file), { recursive: true, force: true });
  }
};

for (const name of fs.readdirSync(dir)) {
  const file = path.join(dir, name);
  if (talk && name === COMPANION) continue;
  if (keep === 'keep' && name === 'projects' && fs.lstatSync(file).isDirectory()) { clean(name); continue; }
  fs.rmSync(file, { recursive: true, force: true });
}
fs.writeFileSync(path.join(dir, STATE), JSON.stringify(state), { mode: 0o600 });
fs.writeFileSync(path.join(dir, SETTINGS), JSON.stringify(settings), { mode: 0o600 });
