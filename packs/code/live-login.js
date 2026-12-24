// What one session leaves in the sign-in volume must not reach the next one: a hook, an MCP server or a
// transcript written there by a misled session would run, or be read, in the following session of the project.
// Keeps the sign-in, and what the person accepted by hand (plain flags, never a list, a command or a key); removes the rest. Run as Claude Code's account, before it.
// node live-login.js <configuration folder> <work folder>
'use strict';
const fs = require('fs');
const path = require('path');

const [dir, work] = process.argv.slice(2);
const CREDENTIALS = '.credentials.json', STATE = '.claude.json', SETTINGS = 'settings.json';
const ACCOUNT = 'oauthAccount', TEXTS = ['theme', 'userID', 'installMethod', 'lastOnboardingVersion', 'firstStartTime'];

const read = (name) => {
  try {
    const value = JSON.parse(fs.readFileSync(path.join(dir, name), 'utf8'));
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

for (const name of fs.readdirSync(dir)) {
  const file = path.join(dir, name);
  if (name === CREDENTIALS && fs.lstatSync(file).isFile()) continue;
  fs.rmSync(file, { recursive: true, force: true });
}
fs.writeFileSync(path.join(dir, STATE), JSON.stringify(state), { mode: 0o600 });
fs.writeFileSync(path.join(dir, SETTINGS), JSON.stringify(settings), { mode: 0o600 });
