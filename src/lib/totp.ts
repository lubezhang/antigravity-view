/**
 * Pure TypeScript RFC 6238 HMAC-SHA1 TOTP engine.
 * Synchronous pure-JS SHA-1 / HMAC-SHA1 with zero async/IPC overhead so 2FA vault
 * views can tick at 1s smoothly inside React render cycles.
 */

export interface TotpResult {
  /** Raw numeric OTP string, e.g. "123456" */
  code: string;
  /** Human-readable grouped OTP string, e.g. "123 456" or "1234 5678" */
  formatted: string;
  /** Seconds remaining in the current period (1..period) */
  remainingSeconds: number;
  /** Period length in seconds (default 30) */
  period: number;
}

export interface ParsedOtpAuth {
  label: string;
  issuer?: string;
  accountEmail?: string;
  secret: string;
  digits: number;
  period: number;
}

export interface BuildOtpAuthInput {
  label: string;
  issuer?: string | null;
  secret: string;
  digits?: number;
  period?: number;
}

const BASE32_ALPHABET = 'ABCDEFGHIJKLMNOPQRSTUVWXYZ234567';
const BASE32_LOOKUP: ReadonlyMap<number, number> = (() => {
  const map = new Map<number, number>();
  for (let i = 0; i < BASE32_ALPHABET.length; i += 1) {
    map.set(BASE32_ALPHABET.charCodeAt(i), i);
  }
  return map;
})();

/**
 * Normalize a raw Base32 secret: uppercase and strip all characters outside A-Z / 2-7.
 * Matches Swift & Rust `TotpGenerator.normalizeBase32`.
 */
export function normalizeBase32(raw: string): string {
  const upper = raw.toUpperCase();
  let out = '';
  for (let i = 0; i < upper.length; i += 1) {
    const code = upper.charCodeAt(i);
    if ((code >= 65 && code <= 90) || (code >= 50 && code <= 55)) {
      out += upper[i];
    }
  }
  return out;
}

/**
 * Decode an RFC 4648 Base32 string into raw key bytes.
 * Returns null if the normalized secret is empty or produces zero bytes.
 */
export function decodeBase32(input: string): Uint8Array | null {
  const cleaned = normalizeBase32(input);
  if (cleaned.length === 0) return null;

  const output = new Uint8Array(Math.floor((cleaned.length * 5) / 8));
  let buffer = 0;
  let bitsLeft = 0;
  let outIndex = 0;

  for (let i = 0; i < cleaned.length; i += 1) {
    const val = BASE32_LOOKUP.get(cleaned.charCodeAt(i));
    if (val === undefined) return null;
    buffer = (buffer << 5) | val;
    bitsLeft += 5;
    if (bitsLeft >= 8) {
      bitsLeft -= 8;
      output[outIndex] = (buffer >>> bitsLeft) & 0xff;
      outIndex += 1;
    }
  }

  return outIndex === 0 ? null : output.subarray(0, outIndex);
}

function rotl32(value: number, shift: number): number {
  return ((value << shift) | (value >>> (32 - shift))) >>> 0;
}

/**
 * Pure synchronous FIPS 180-4 SHA-1 implementation.
 */
export function sha1(message: Uint8Array): Uint8Array {
  const msgLen = message.length;
  const bitLenHi = Math.floor((msgLen * 8) / 0x100000000);
  const bitLenLo = (msgLen * 8) >>> 0;

  // Pad to 56 mod 64 bytes, plus 8 bytes for 64-bit big-endian bit length
  const paddedLen = Math.ceil((msgLen + 9) / 64) * 64;
  const padded = new Uint8Array(paddedLen);
  padded.set(message, 0);
  padded[msgLen] = 0x80;

  const view = new DataView(padded.buffer, padded.byteOffset, padded.byteLength);
  view.setUint32(paddedLen - 8, bitLenHi, false);
  view.setUint32(paddedLen - 4, bitLenLo, false);

  let h0 = 0x67452301;
  let h1 = 0xefcdab89;
  let h2 = 0x98badcfe;
  let h3 = 0x10325476;
  let h4 = 0xc3d2e1f0;

  const w = new Uint32Array(80);

  for (let offset = 0; offset < paddedLen; offset += 64) {
    for (let i = 0; i < 16; i += 1) {
      w[i] = view.getUint32(offset + i * 4, false);
    }
    for (let i = 16; i < 80; i += 1) {
      w[i] = rotl32(w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16], 1);
    }

    let a = h0;
    let b = h1;
    let c = h2;
    let d = h3;
    let e = h4;

    for (let i = 0; i < 80; i += 1) {
      let f: number;
      let k: number;
      if (i < 20) {
        f = (b & c) | (~b & d);
        k = 0x5a827999;
      } else if (i < 40) {
        f = b ^ c ^ d;
        k = 0x6ed9eba1;
      } else if (i < 60) {
        f = (b & c) | (b & d) | (c & d);
        k = 0x8f1bbcdc;
      } else {
        f = b ^ c ^ d;
        k = 0xca62c1d6;
      }

      const temp = (rotl32(a, 5) + f + e + k + w[i]) >>> 0;
      e = d;
      d = c;
      c = rotl32(b, 30);
      b = a;
      a = temp;
    }

    h0 = (h0 + a) >>> 0;
    h1 = (h1 + b) >>> 0;
    h2 = (h2 + c) >>> 0;
    h3 = (h3 + d) >>> 0;
    h4 = (h4 + e) >>> 0;
  }

  const digest = new Uint8Array(20);
  const outView = new DataView(digest.buffer);
  outView.setUint32(0, h0, false);
  outView.setUint32(4, h1, false);
  outView.setUint32(8, h2, false);
  outView.setUint32(12, h3, false);
  outView.setUint32(16, h4, false);
  return digest;
}

/**
 * Pure synchronous RFC 2104 HMAC-SHA1.
 */
export function hmacSha1(key: Uint8Array, message: Uint8Array): Uint8Array {
  const blockSize = 64;
  const normalizedKey = key.length > blockSize ? sha1(key) : key;

  const oKeyPad = new Uint8Array(blockSize + 20);
  const iKeyPad = new Uint8Array(blockSize + message.length);

  for (let i = 0; i < blockSize; i += 1) {
    const k = i < normalizedKey.length ? normalizedKey[i] : 0;
    oKeyPad[i] = k ^ 0x5c;
    iKeyPad[i] = k ^ 0x36;
  }

  iKeyPad.set(message, blockSize);
  const innerHash = sha1(iKeyPad);
  oKeyPad.set(innerHash, blockSize);
  return sha1(oKeyPad);
}

/**
 * Group an OTP code for legible display ("123456" -> "123 456", "12345678" -> "1234 5678").
 */
export function formatTotpCode(code: string): string {
  if (code.length === 6) {
    return `${code.slice(0, 3)} ${code.slice(3)}`;
  }
  if (code.length === 8) {
    return `${code.slice(0, 4)} ${code.slice(4)}`;
  }
  if (code.length === 7) {
    return `${code.slice(0, 3)} ${code.slice(3)}`;
  }
  return code;
}

/**
 * Generate an RFC 6238 HMAC-SHA1 TOTP code synchronously.
 * Matches Swift & Rust `TotpGenerator.generate`.
 */
export function generateTotp(
  secret: string,
  digits = 6,
  period = 30,
  nowSec = Math.floor(Date.now() / 1000)
): TotpResult | null {
  if (!Number.isFinite(period) || period <= 0) return null;
  if (!Number.isFinite(nowSec) || nowSec < 0) return null;

  const safePeriod = Math.floor(period);
  const safeNow = Math.floor(nowSec);
  const keyData = decodeBase32(secret);
  if (!keyData) return null;

  const counter = Math.floor(safeNow / safePeriod);
  const remainingSeconds = safePeriod - (safeNow % safePeriod);

  const counterBytes = new Uint8Array(8);
  const counterView = new DataView(counterBytes.buffer);
  const hi = Math.floor(counter / 0x100000000);
  const lo = counter >>> 0;
  counterView.setUint32(0, hi, false);
  counterView.setUint32(4, lo, false);

  const digest = hmacSha1(keyData, counterBytes);
  const offset = digest[digest.length - 1] & 0x0f;
  const truncated =
    (((digest[offset] & 0x7f) << 24) |
      ((digest[offset + 1] & 0xff) << 16) |
      ((digest[offset + 2] & 0xff) << 8) |
      (digest[offset + 3] & 0xff)) >>>
    0;

  const clampedDigits = Math.max(6, Math.min(8, Math.floor(digits)));
  const modulo = 10 ** clampedDigits;
  const otp = truncated % modulo;
  const code = String(otp).padStart(clampedDigits, '0');

  return {
    code,
    formatted: formatTotpCode(code),
    remainingSeconds,
    period: safePeriod,
  };
}

/**
 * Parse an `otpauth://totp/...` URI into normalized TOTP parameters.
 * Matches Swift & Rust `TotpGenerator.parseOtpauthURI`.
 */
export function parseOtpAuthUri(uriString: string): ParsedOtpAuth | null {
  const trimmed = uriString.trim();
  if (!trimmed) return null;

  let parsed: URL;
  try {
    parsed = new URL(trimmed);
  } catch {
    return null;
  }

  if (parsed.protocol.toLowerCase() !== 'otpauth:') return null;
  if (parsed.hostname.toLowerCase() !== 'totp') return null;

  const params = new Map<string, string>();
  parsed.searchParams.forEach((value, key) => {
    params.set(key.toLowerCase(), value);
  });

  const rawSecret = params.get('secret');
  if (!rawSecret) return null;
  const normalizedSecret = normalizeBase32(rawSecret);
  if (!normalizedSecret) return null;

  const rawPath = parsed.pathname.replace(/^\/+|\/+$/g, '');
  let decodedPath = rawPath;
  try {
    decodedPath = decodeURIComponent(rawPath);
  } catch {
    decodedPath = rawPath;
  }

  const colonIdx = decodedPath.indexOf(':');
  let issuer: string | undefined;
  let label: string;

  if (colonIdx !== -1) {
    const prefix = decodedPath.slice(0, colonIdx);
    const rest = decodedPath.slice(colonIdx + 1).trim();
    issuer = params.get('issuer') ?? (prefix || undefined);
    label = rest || 'TOTP';
  } else {
    issuer = params.get('issuer') ?? undefined;
    label = decodedPath || 'TOTP';
  }

  const accountEmail = label.includes('@') ? label : undefined;

  const parsedDigits = Number.parseInt(params.get('digits') ?? '', 10);
  const digits = Number.isFinite(parsedDigits) && parsedDigits >= 6 && parsedDigits <= 8 ? parsedDigits : 6;

  const parsedPeriod = Number.parseInt(params.get('period') ?? '', 10);
  const period = Number.isFinite(parsedPeriod) && parsedPeriod > 0 ? parsedPeriod : 30;

  return {
    label,
    issuer,
    accountEmail,
    secret: normalizedSecret,
    digits,
    period,
  };
}

/**
 * Build an `otpauth://totp/...` URI suitable for QR code generation and export.
 * Matches Swift & Rust `TotpGenerator.buildOtpauthURI`.
 */
export function buildOtpAuthUri(entry: BuildOtpAuthInput): string {
  const issuer = entry.issuer?.trim() || 'Antigravity';
  const label = entry.label.trim() || 'TOTP';
  const secret = normalizeBase32(entry.secret);
  const digits = Math.max(6, Math.min(8, Math.floor(entry.digits ?? 6)));
  const period = Math.max(1, Math.floor(entry.period ?? 30));

  const combinedLabel = `${issuer}:${label}`;
  const encodedPath = encodeURIComponent(combinedLabel).replace(/%3A/gi, ':');
  const encodedIssuer = encodeURIComponent(issuer);

  return `otpauth://totp/${encodedPath}?secret=${secret}&issuer=${encodedIssuer}&digits=${digits}&period=${period}`;
}
