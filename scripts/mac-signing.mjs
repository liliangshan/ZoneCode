// Native macOS test builds only. The repository never supplies an arbitrary signer or a private key.
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { X509Certificate } from 'node:crypto';
import { lstatSync, mkdtempSync, readFileSync, readdirSync, rmSync } from 'node:fs';
import { homedir } from 'node:os';
import { join } from 'node:path';

const name = 'ZoneCode Development';
const login = join(homedir(), 'Library/Keychains/login.keychain-db');
const identifier = 'dev.zonecode.desktop';

// A clean checkout without a pin retains ad hoc builds. A broken pin is not an opt-out.
export function developmentPin(root) {
  const path = join(root, '.zonecode-development.sha256');
  const stat = lstatSync(path, { throwIfNoEntry: false });
  if (!stat) return null;
  assert(stat.isFile() && stat.nlink === 1 && stat.size <= 66, 'Invalid local signing pin file');
  const pin = readFileSync(path, 'utf8').trim().toLowerCase();
  assert.match(pin, /^[0-9a-f]{64}$/, 'Expected a single SHA-256 certificate fingerprint');
  return pin;
}

function checkCertificate(bytes, pin) {
  const cert = new X509Certificate(bytes);
  assert.equal(cert.fingerprint256.replaceAll(':', '').toLowerCase(), pin, 'Development certificate fingerprint mismatch');
  assert.equal(cert.subject, `CN=${name}`);
  assert.equal(cert.issuer, cert.subject);
  assert(!cert.ca && cert.verify(cert.publicKey), 'Expected a self-signed, non-CA development certificate');
  assert.deepEqual(cert.keyUsage, ['1.3.6.1.5.5.7.3.3'], 'Expected code signing only');
  const now = Date.now();
  assert(Date.parse(cert.validFrom) <= now && now < Date.parse(cert.validTo), 'Development certificate not currently valid');
  // Apple codesign selects an exact identity via its 40-hex certificate digest, not the display name.
  return cert.fingerprint.replaceAll(':', '').toLowerCase();
}

export function signingArgs(pin) {
  if (pin === null) return ['--sign', '-'];
  const pem = execFileSync('/usr/bin/security', ['find-certificate', '-a', '-c', name, '-p', login],
    { encoding: 'utf8', timeout: 15000 });
  assert.equal(pem.match(/-----BEGIN CERTIFICATE-----/g)?.length, 1, 'Missing or ambiguous ZoneCode Development certificate');
  return ['--sign', checkCertificate(pem, pin), '--keychain', login];
}

// Validate the signed bundle itself, including after ZIP extraction. No signing key is needed for audit.
export function verifyMacSignature(app, pin, scratch) {
  const args = ['--verify', '--deep', '--strict'];
  if (pin !== null) {
    const dir = mkdtempSync(join(scratch, '.verify-cert-'));
    try {
      const prefix = join(dir, 'cert');
      execFileSync('/usr/bin/codesign', ['-d', `--extract-certificates=${prefix}`, app], { stdio: 'pipe' });
      assert.deepEqual(readdirSync(dir), ['cert0'], 'Expected one local signing certificate');
      const leaf = checkCertificate(readFileSync(`${prefix}0`), pin);
      const requirement = `identifier "${identifier}" and certificate leaf = H"${leaf}"`;
      args.push(`-R=${requirement}`);
      const details = execFileSync('/usr/bin/codesign', ['-d', '-r-', app], { encoding: 'utf8', stdio: 'pipe' });
      assert.equal(details.trim(), `designated => ${requirement}`, 'Expected a build-independent designated requirement');
    } finally { rmSync(dir, { recursive: true, force: true }); }
  }
  execFileSync('/usr/bin/codesign', [...args, app], { stdio: 'pipe' });
}
