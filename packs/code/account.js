// Says whose Claude sign-in this is, as Claude's own server answers for its token. What the sign-in's folder says of
// itself proves nothing: every live session can write there, and a misled one could put another account's sign-in in it.
// The sign-in (.credentials.json) comes on the standard input, so that root never opens a file of the sessions' account.
// node account.js [who]   prints the account's id, and with `who` its email address too, for the person to recognise.
// Exit: 0 said, 2 refused (no sign-in, or its access has ended), 3 no usable answer.
'use strict';
const SERVER = process.env.TALIXIO_CODE_CLAUDE_API || 'https://api.anthropic.com', PROFILE = '/api/oauth/profile';
const SECONDS = 20, REFUSED = 2, NO_ANSWER = 3;
const ID = /^[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}$/;

const input = async () => {
  let text = '';
  for await (const piece of process.stdin) text += piece;
  return text;
};
const token = (text) => {
  try {
    const { accessToken, expiresAt } = JSON.parse(text).claudeAiOauth;
    return /^[\x21-\x7e]+$/.test(accessToken) && !(expiresAt <= Date.now()) ? accessToken : '';
  } catch {
    return '';
  }
};

(async () => {
  const given = token(await input());
  if (!given) return REFUSED;
  const answer = await fetch(SERVER + PROFILE, {
    redirect: 'error', signal: AbortSignal.timeout(SECONDS * 1000), headers: { Authorization: 'Bearer ' + given, Accept: 'application/json' },
  });
  if (answer.status === 401 || answer.status === 403) return REFUSED;
  const account = answer.ok ? (await answer.json()).account : null;
  if (!account || !ID.test(account.uuid)) return NO_ANSWER;
  console.log(account.uuid + (process.argv[2] === 'who' ? ' ' + String(account.email || '?').replace(/[^\x21-\x7e]/g, '?').slice(0, 200) : ''));
  return 0;
})().catch(() => NO_ANSWER).then((code) => { process.exitCode = code; });
