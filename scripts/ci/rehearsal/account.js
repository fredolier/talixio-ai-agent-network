// stand-in for account.js in the rehearsal, which has no account at Claude's: a sign-in's token there is its account's id
'use strict';
let text = '';
process.stdin.on('data', (piece) => { text += piece; }).on('end', () => {
  const id = (/"accessToken":"([0-9a-f-]{36})"/.exec(text) || [])[1];
  if (id) console.log(id); else process.exitCode = 2;
});
