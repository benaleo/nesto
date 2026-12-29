const TIMEOUT_MS = 60_000;
const ATTEMPTS = 2;

export async function ping(url, { fetchImpl = fetch, log = console.log } = {}) {
  if (new URL(url).protocol !== 'https:') throw new Error('health url must be https');

  for (let attempt = 1; attempt <= ATTEMPTS; attempt++) {
    const started = Date.now();
    let status;
    try {
      const res = await fetchImpl(url, {
        cache: 'no-store',
        redirect: 'manual',
        headers: { 'user-agent': 'nesto-keepalive' },
        signal: AbortSignal.timeout(TIMEOUT_MS),
      });
      status = res.status;
      // a failed cancel must not fail a healthy ping
      res.body?.cancel().catch(() => {});
    } catch (err) {
      status = err?.name === 'TimeoutError' ? 'timeout' : 'error';
    }
    log(`keepalive ${status} ${Date.now() - started}ms`);
    if (status >= 200 && status < 300) return;
  }
  throw new Error('keepalive failed');
}

export default {
  scheduled(event, env, ctx) {
    ctx.waitUntil(ping(env.HEALTH_URL));
  },
  fetch() {
    return new Response('Not found', { status: 404 });
  },
};
