const https = require('https');
const fs = require('fs');
const path = require('path');
const TOKEN = fs.readFileSync(path.join(process.env.TEMP, 'ghtok.txt'), 'utf8').trim();
const REPO = 'TheZhuDaXian/runtoy';
function call(method, p, body) {
  return new Promise((resolve, reject) => {
    const data = body ? JSON.stringify(body) : null;
    const headers = { 'User-Agent': 'runtoy', Accept: 'application/vnd.github+json', Authorization: 'Bearer ' + TOKEN };
    if (data) { headers['Content-Type'] = 'application/json'; headers['Content-Length'] = Buffer.byteLength(data); }
    const req = https.request({ hostname: 'api.github.com', path: p, method, headers }, (res) => {
      const chunks = [];
      res.on('data', (c) => chunks.push(c));
      res.on('end', () => resolve({ status: res.statusCode, body: Buffer.concat(chunks).toString() }));
    });
    req.on('error', reject);
    if (data) req.write(data);
    req.end();
  });
}
(async () => {
  const wfs = JSON.parse((await call('GET', '/repos/' + REPO + '/actions/workflows')).body);
  const rel = wfs.workflows.find((w) => w.path.includes('release.yml'));
  const r = await call('POST', '/repos/' + REPO + '/actions/workflows/' + rel.id + '/dispatches', { ref: 'main', inputs: { version: '' } });
  console.log('dispatch status:', r.status);
  await new Promise((r2) => setTimeout(r2, 4000));
  const a = JSON.parse((await call('GET', '/repos/' + REPO + '/actions/runs?per_page=3')).body);
  for (const w of a.workflow_runs) console.log('RUN', w.id, w.name, w.head_sha.slice(0,7), w.status, w.conclusion || '-');
})().catch((e) => console.log('ERR', e.message));