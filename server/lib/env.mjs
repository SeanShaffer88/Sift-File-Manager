// The environment inspector's one rule: a secret's value never leaves the
// server.
//
// The panel lists the names and values of the server process's own
// environment, so a person can see what Sift was started with. A name that
// holds a key, a token, a secret or a password is listed by name only: its
// value is not sent to the page, and so cannot be read out of the page, the
// network log or a screenshot of either. "Set, hidden" is all the page ever
// knows, and the tests hold that by putting a value in a secret-named
// variable and looking for it in the answer.

const HIDDEN = /(KEY|TOKEN|SECRET|PASSWORD)/i;

/** True when a variable's name says it holds a secret. */
export function isSensitiveKey(name) {
  return HIDDEN.test(String(name));
}

/**
 * The environment as the panel may see it: sorted by name, each entry
 * { name, hidden, value } with value null exactly when hidden is true.
 */
export function maskEnv(env = process.env) {
  return Object.keys(env)
    .sort((a, b) => (a < b ? -1 : a > b ? 1 : 0))
    .map((name) => {
      const hidden = isSensitiveKey(name);
      return { name, hidden, value: hidden ? null : String(env[name] ?? '') };
    });
}
