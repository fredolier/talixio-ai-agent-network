// The session's way out when the operator restricts it (CODE_EGRESS_HOSTS): an HTTPS proxy on
// the container's loopback that opens a tunnel (CONNECT) only to the hosts of its list. Run by
// the session script as root; the firewall sends nothing of Claude Code's account anywhere else.
// node egress.js <port> <hosts file> <log file>
// A line of the hosts file: `host` (port 443), `host:port`, or `.domain` (any name under it, 443).
'use strict';
const net = require('net');
const fs = require('fs');
const dns = require('dns');

const [port, hostsFile, logFile] = process.argv.slice(2);
const rules = fs.readFileSync(hostsFile, 'utf8').split('\n').map((l) => l.trim().toLowerCase()).filter(Boolean);

function allowed(host, p) {
  return rules.some((rule) => {
    const [name, rulePort] = rule.startsWith('.') ? [rule, '443'] : rule.includes(':') ? rule.split(':') : [rule, '443'];
    if (String(p) !== rulePort) return false;
    return name.startsWith('.') ? host.endsWith(name) && host.length > name.length : host === name;
  });
}

// a name of the list that resolves to the container's host, the local network or a cloud's
// metadata address is not followed (a wildcard's subdomain is not always the operator's)
function inside(ip) {
  if (net.isIPv6(ip)) {
    const v = ip.toLowerCase();
    if (/^::ffff:\d+\.\d+\.\d+\.\d+$/.test(v)) return inside(v.slice(7));
    // only the public range (2000::/3), less the forms that carry an IPv4 address (6to4, Teredo)
    return !/^[23][0-9a-f]{3}:/.test(v) || v.startsWith('2002:') || /^2001:(0{1,4})?:/.test(v);
  }
  const [a, b] = ip.split('.').map(Number);
  return a === 10 || a === 127 || a === 0 || (a === 169 && b === 254) || (a === 172 && b >= 16 && b < 32) || (a === 192 && b === 168) || (a === 100 && b >= 64 && b < 128) || (a === 198 && (b === 18 || b === 19)) || a >= 224;
}

function log(line) {
  try {
    fs.appendFileSync(logFile, line + '\n');
  } catch (e) {
    // the log is a courtesy; the decision does not depend on it
  }
}

const server = net.createServer((client) => {
  client.setTimeout(30000, () => client.destroy());
  let head = Buffer.alloc(0);
  const onData = (chunk) => {
    head = Buffer.concat([head, chunk]);
    const end = head.indexOf('\r\n\r\n');
    if (end < 0) {
      if (head.length > 8192) client.destroy();
      return;
    }
    client.removeListener('data', onData);
    const first = head.slice(0, head.indexOf('\r\n')).toString('latin1');
    const m = /^CONNECT ([A-Za-z0-9.-]{1,253}):(\d{1,5}) HTTP\/1\.[01]$/.exec(first);
    if (!m) {
      log('refused (not a tunnel): ' + first.slice(0, 120).replace(/[^\x20-\x7e]/g, '?'));
      client.end('HTTP/1.1 405 Only CONNECT to an allowed host\r\nConnection: close\r\n\r\n');
      return;
    }
    const host = m[1].toLowerCase().replace(/\.$/, '');
    const p = Number(m[2]);
    if (!allowed(host, p)) {
      log('blocked: ' + host + ':' + p);
      client.end('HTTP/1.1 403 Host not allowed for this session\r\nConnection: close\r\n\r\n');
      return;
    }
    const literal = net.isIP(host) !== 0; // an address the operator wrote as such is taken as written
    dns.lookup(host, { all: false }, (err, address) => {
      if (err || (!literal && inside(address))) {
        log('blocked (' + (err ? 'no address' : 'inside address ' + address) + '): ' + host + ':' + p);
        client.end('HTTP/1.1 403 Host not reachable for this session\r\nConnection: close\r\n\r\n');
        return;
      }
      tunnel(client, head, end, address, p);
    });
  };
  client.on('data', onData);
  client.on('error', () => {});
});

function tunnel(client, head, end, address, p) {
  const upstream = net.connect({ host: address, port: p }, () => {
    client.setTimeout(0);
    client.write('HTTP/1.1 200 Connection established\r\n\r\n');
    const rest = head.slice(end + 4);
    if (rest.length) upstream.write(rest);
    client.pipe(upstream);
    upstream.pipe(client);
  });
  upstream.on('error', () => client.end('HTTP/1.1 502 Unreachable\r\nConnection: close\r\n\r\n'));
  client.on('error', () => upstream.destroy());
  client.on('close', () => upstream.destroy());
}
server.listen(Number(port), '127.0.0.1', () => log('listening'));
