// A ULID: 48 bits of the time in milliseconds, then 80 random bits, in Crockford base 32.
// Not `crypto.randomUUID`, which a page served over plain http does not have.
const ALPHABET = "0123456789ABCDEFGHJKMNPQRSTVWXYZ";

export function opId(): string {
  let time = Date.now();
  let out = "";
  for (let i = 0; i < 10; i++) {
    out = ALPHABET[time % 32] + out;
    time = Math.floor(time / 32);
  }
  const bytes = crypto.getRandomValues(new Uint8Array(10));
  let bits = 0;
  let have = 0;
  for (const byte of bytes) {
    bits = (bits << 8) | byte;
    have += 8;
    while (have >= 5) {
      out += ALPHABET[(bits >> (have - 5)) & 31];
      have -= 5;
    }
    bits &= (1 << have) - 1;
  }
  return out;
}
