// SPDX-License-Identifier: Apache-2.0
import assert from 'node:assert/strict';
import test from 'node:test';
import { domainVerification, museChallenge } from '../src/domain-verification.ts';

const challengePath = 'https://relay.example/.well-known/openai-apps-challenge';
const request = (url = challengePath, init?: RequestInit) => new Request(url, init);

async function responseBytes(response: Response) {
  return new Uint8Array(await response.arrayBuffer());
}

test('returns the exact challenge bytes with the required headers', async () => {
  const token = '!AZaz09~';
  const response = domainVerification(request(), token);

  assert.ok(response);
  assert.equal(response.status, 200);
  assert.deepEqual(await responseBytes(response), new TextEncoder().encode(token));
  assert.equal(response.headers.get('content-type'), 'text/plain;charset=utf-8');
  assert.equal(response.headers.get('cache-control'), 'no-store');
  assert.equal(response.headers.get('x-content-type-options'), 'nosniff');
});

test('returns 404 for absent and invalid challenge values', () => {
  for (const token of [undefined, null, '', 1, {}, ' ', '\t', '\n', 'a'.repeat(4097), 'é', '\u0000', 'a b']) {
    const response = domainVerification(request(), token);
    assert.ok(response);
    assert.equal(response.status, 404, `token=${String(token)}`);
  }
});

test('accepts the printable ASCII length boundaries', async () => {
  for (const token of ['!', '~'.repeat(4096)]) {
    const response = domainVerification(request(), token);
    assert.ok(response);
    assert.equal(response.status, 200);
    assert.deepEqual(await responseBytes(response), new TextEncoder().encode(token));
  }
});

test('only GET serves the exact pathname', () => {
  for (const method of ['POST', 'PUT', 'PATCH', 'DELETE', 'HEAD', 'OPTIONS']) {
    const response = domainVerification(request(challengePath, { method }), 'valid-token');
    assert.ok(response);
    assert.equal(response.status, 405, method);
    assert.equal(response.headers.get('allow'), 'GET');
  }

  for (const url of [
    'https://relay.example/.well-known/openai-apps-challenge/',
    'https://relay.example/.well-known/openai-apps-challenge/extra',
    'https://relay.example/.well-known/openai-apps-challenge%2F',
    'https://relay.example/.well-known/openai-apps-challenge.json',
    'https://relay.example/other/.well-known/openai-apps-challenge',
    'https://relay.example/.well-known/openai-apps-challengeish',
  ]) {
    assert.equal(domainVerification(request(url), 'valid-token'), null, url);
  }

  assert.equal(domainVerification(request('https://relay.example/.well-known/openai-apps-challenge?token=request-value'), 'valid-token')?.status, 200);
  assert.equal(domainVerification(request('http://untrusted.example/.well-known/openai-apps-challenge'), 'valid-token')?.status, 200);
});

test('does not reflect request values in the successful body', async () => {
  const response = domainVerification(
    request('https://relay.example/.well-known/openai-apps-challenge?secret=request-value', {
      headers: { 'x-request-value': 'header-value' },
    }),
    'operator-value',
  );

  assert.ok(response);
  const body = new TextDecoder().decode(await responseBytes(response));
  assert.equal(body, 'operator-value');
  assert.equal(body.includes('request-value'), false);
  assert.equal(body.includes('header-value'), false);
});

test('the Muse challenge answers only the configured token, only while it lives', async () => {
  const token = 'a1'.repeat(32);
  const now = 1_800_000_000_000;
  const clock = () => now;
  const url = (value = token) => `https://relay.example/.well-known/muse-challenge/${value}`;
  const configured = `${token}:${now + 24 * 60 * 60 * 1000}`;
  const response = museChallenge(request(url()), configured, clock);
  assert.ok(response);
  assert.equal(response.status, 200);
  assert.equal(await response.text(), `muse-challenge=${token}`);
  assert.equal(response.headers.get('content-type'), 'text/plain;charset=utf-8');
  assert.equal(response.headers.get('cache-control'), 'no-store');
  assert.equal(response.headers.get('x-content-type-options'), 'nosniff');
  assert.equal(response.headers.has('location'), false, 'no redirect');
  // Another token, a case change, and an unconfigured relay all say nothing.
  assert.equal(museChallenge(request(url('b2'.repeat(32))), configured, clock)?.status, 404);
  assert.equal(museChallenge(request(url(token.toUpperCase())), configured, clock)?.status, 404);
  for (const value of [undefined, null, '', token, `${token}:`, `${token}:soon`, `${token}:${now}`,
    `${token}:${now - 1}`, `${token}:${now + 48 * 60 * 60 * 1000 + 1}`, `${token}:${now + 365 * 86_400_000}`,
    `${'z'.repeat(64)}:${now + 1000}`, `${token}:${now + 1000}:extra`, 7, {}]) {
    assert.equal(museChallenge(request(url()), value, clock)?.status, 404, JSON.stringify(value));
  }
  // The 48-hour boundary itself still serves, and expiry is the clock's word.
  assert.equal(museChallenge(request(url()), `${token}:${now + 48 * 60 * 60 * 1000}`, clock)?.status, 200);
  assert.equal(museChallenge(request(url()), configured, () => now + 24 * 60 * 60 * 1000)?.status, 404);
  for (const method of ['POST', 'PUT', 'DELETE', 'HEAD', 'OPTIONS']) {
    assert.equal(museChallenge(request(url(), { method }), configured, clock)?.status, 405, method);
  }
  // Anything that is not exactly the challenge path is not this route.
  for (const other of [
    'https://relay.example/.well-known/muse-challenge',
    `https://relay.example/.well-known/muse-challenge/${token}/`,
    `https://relay.example/.well-known/muse-challenge/${token}/extra`,
    `https://relay.example/.well-known/muse-challenge/${token.slice(2)}`,
    `https://relay.example/.well-known/muse-challenge/${token}ab`,
    `https://relay.example/.well-known/muse-challenge/${'g'.repeat(64)}`,
    `https://relay.example/other/.well-known/muse-challenge/${token}`,
  ]) {
    assert.equal(museChallenge(request(other), configured, clock), null, other);
  }
});
