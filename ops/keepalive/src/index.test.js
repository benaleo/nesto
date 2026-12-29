import test from 'node:test';
import assert from 'node:assert/strict';
import { ping } from './index.js';

const url = 'https://example.test/healthz';
const log = () => {};

test('rejects http', async () => {
  let calls = 0;
  const fetchImpl = async () => ({ status: (calls++, 200) });
  await assert.rejects(ping('http://example.test', { fetchImpl, log }), /must be https/);
  assert.equal(calls, 0);
});

test('only 2xx counts, two attempts', async () => {
  let calls = 0;
  const fetchImpl = async () => ({ status: (calls++, 302) });
  await assert.rejects(ping(url, { fetchImpl, log }));
  assert.equal(calls, 2);
});

test('second attempt can succeed', async () => {
  const statuses = [503, 200];
  await ping(url, { fetchImpl: async () => ({ status: statuses.shift() }), log });
});
