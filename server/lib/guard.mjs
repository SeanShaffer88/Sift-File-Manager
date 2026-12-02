// Who may talk to the server.
//
// The API can move and delete files, and start a program. It has no password.
// What keeps it private is where it listens and whom it answers:
//
//  1. It listens on the loopback address unless HOST says otherwise
//     (server/index.mjs), so another machine cannot connect at all.
//
//  2. Every request must name this server in its Host header. A page on
//     another site whose name has been made to resolve to 127.0.0.1 ("DNS
//     rebinding") does reach the socket, but its requests carry the other
//     site's name, and they are refused here.
//
//  3. A request to /api/ that the browser says comes from another site
//     (Sec-Fetch-Site), or whose Origin is not this server, is refused. That
//     is what stops a web page from posting to http://localhost:5173/api/….
//     A request with neither header is not from a browser's page, and is let
//     through: curl, a script, a test.
//
// What this does not do is tell one local program from another. Anything
// running on this machine that can open the port can use the API, as any user
// of the machine: there is no token. docs/OPERATING.md says what that leaves.
//
// Pure functions over a method, a path and headers, so that every rule can be
// tested without a socket.

const LOOPBACK = new Set(['localhost', '127.0.0.1', '::1']);
const WILDCARD_BINDS = new Set(['0.0.0.0', '::', '']);

/** `name:port`, `[v6]:port` or a bare name, as `{ host, port }` in lower case. */
export function splitHost(value) {
  const text = String(value ?? '').trim().toLowerCase();
  if (!text) return null;
  if (text.startsWith('[')) {
    const end = text.indexOf(']');
    if (end < 0) return null;
    const rest = text.slice(end + 1);
    if (rest && !/^:\d+$/.test(rest)) return null;
    return { host: text.slice(1, end), port: rest ? rest.slice(1) : '' };
  }
  const colon = text.lastIndexOf(':');
  // More than one colon and no brackets is a bare IPv6 address.
  if (colon >= 0 && text.indexOf(':') === colon) {
    if (!/^\d*$/.test(text.slice(colon + 1))) return null;
    return { host: text.slice(0, colon), port: text.slice(colon + 1) };
  }
  return { host: text, port: '' };
}

/** `SIFT_ALLOWED_HOSTS`: names separated by commas. `.example.com` is a suffix, `*` is everything. */
export function parseAllowedHosts(value) {
  return String(value ?? '')
    .split(',')
    .map((s) => s.trim().toLowerCase())
    .filter(Boolean);
}

/**
 * Build the check for one server.
 *
 * @param {object} o
 * @param {string} [o.bind]   the address the server listens on
 * @param {string[]} [o.extraHosts] names it also answers to
 * @returns {(req: {method?: string, headers: object}, pathname: string) => null | {status: number, error: string}}
 */
export function makeGuard({ bind = '127.0.0.1', extraHosts = [] } = {}) {
  const open = extraHosts.includes('*');
  const exact = new Set(extraHosts.filter((h) => h !== '*' && !h.startsWith('.')));
  const suffixes = extraHosts.filter((h) => h.startsWith('.') && h.length > 1);
  const bound = String(bind || '').toLowerCase();
  if (bound && !WILDCARD_BINDS.has(bound)) exact.add(bound);

  const knows = (host) =>
    LOOPBACK.has(host) || exact.has(host) || suffixes.some((s) => host.endsWith(s) || host === s.slice(1));

  return function check(req, pathname) {
    if (open) return null;
    const headers = req.headers || {};

    const named = splitHost(headers.host);
    if (!named || !knows(named.host)) {
      return { status: 403, error: 'this server does not answer to that host name' };
    }

    if (!String(pathname || '').startsWith('/api/')) return null;

    const site = headers['sec-fetch-site'];
    if (site !== undefined && site !== 'same-origin' && site !== 'none') {
      return { status: 403, error: 'the API is not answered across sites' };
    }

    const origin = headers.origin;
    if (origin !== undefined) {
      let from = null;
      try {
        from = new URL(String(origin)).host.toLowerCase();
      } catch {
        from = null; // "null", or not a URL at all
      }
      if (!from || from !== String(headers.host).trim().toLowerCase()) {
        return { status: 403, error: 'the API is not answered across origins' };
      }
    }
    return null;
  };
}

/** True when `bind` reaches further than this machine. */
export function isExposed(bind) {
  const b = String(bind || '').toLowerCase();
  return !LOOPBACK.has(b);
}
