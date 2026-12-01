#!/usr/bin/env node
/**
 * Runtoy CI 自愈助手。
 *
 * 这台机器没有 cargo/rustc，GitHub Actions 是唯一的编译器。反复手敲
 * "推 -> 等 -> 拉日志 -> 找报错" 很浪费，这个脚本把读的一侧自动化：
 *
 *   node scripts/ci-doctor.js            # 最新一次失败的报错摘要
 *   node scripts/ci-doctor.js --run 123  # 指定 run
 *   node scripts/ci-doctor.js --json     # 机读输出，给自动修复循环用
 *
 * 它**不会**自己改代码。自动改写源码之后没人审阅等于赌博；这里负责的是
 * 把"哪一行、什么错、编译器建议怎么改"整理干净，人和 agent 再动手。
 *
 * 依赖：Node 内置模块 + 一个 GitHub token（见下）。不引第三方包。
 *
 * Token 来源，按顺序尝试：
 *   1. 环境变量 GITHUB_TOKEN / GH_TOKEN
 *   2. $TEMP/ghtok.txt（本机现有的 git 凭据缓存）
 *
 * 用法前置：仓库默认 origin 指向 GitHub，工作区有 .git。
 */

const https = require('https');
const fs = require('fs');
const path = require('path');
const zlib = require('zlib');

const REPO = 'TheZhuDaXian/runtoy';

function readToken() {
  for (const key of ['GITHUB_TOKEN', 'GH_TOKEN']) {
    const v = process.env[key];
    if (v && v.trim()) return v.trim();
  }
  const cached = path.join(process.env.TEMP || '/tmp', 'ghtok.txt');
  if (fs.existsSync(cached)) {
    const v = fs.readFileSync(cached, 'utf8').trim();
    if (v) return v;
  }
  return null;
}

const TOKEN = readToken();

function api(pathname, redirects = 0) {
  return new Promise((resolve, reject) => {
    const headers = { 'User-Agent': 'runtoy-ci-doctor', Accept: 'application/vnd.github+json' };
    if (TOKEN) headers.Authorization = 'Bearer ' + TOKEN;
    const req = https.request({ hostname: 'api.github.com', path: pathname, method: 'GET', headers }, (res) => {
      if ((res.statusCode === 301 || res.statusCode === 302) && redirects > 0) {
        res.resume();
        const loc = new URL(res.headers.location);
        const r2 = https.get({ hostname: loc.hostname, path: loc.pathname + loc.search, headers }, (res2) => {
          const chunks = [];
          res2.on('data', (c) => chunks.push(c));
          res2.on('end', () => resolve({ status: res2.statusCode, buf: Buffer.concat(chunks) }));
        });
        r2.on('error', reject);
        return;
      }
      const chunks = [];
      res.on('data', (c) => chunks.push(c));
      res.on('end', () => resolve({ status: res.statusCode, buf: Buffer.concat(chunks) }));
    });
    req.on('error', reject);
    req.setTimeout(60000, () => req.destroy(new Error('timeout')));
    req.end();
  });
}

function unzipOrText(buf) {
  try { return zlib.gunzipSync(buf).toString('utf8'); } catch { return buf.toString('utf8'); }
}

/** 从 Actions 日志里挑出编译错误，丢掉 cargo 的进度噪音。 */
function extractErrors(log) {
  const lines = log.split(/\r?\n/);
  const blocks = [];
  for (let i = 0; i < lines.length; i++) {
    const stripped = lines[i].replace(/^\d{4}-\d\d-\d\dT[\d:.]+Z\s*/, '');
    if (!/^error(\[E\d+\])?:/.test(stripped)) continue;
    const block = [stripped];
    for (let j = i + 1; j < Math.min(i + 22, lines.length); j++) {
      const next = lines[j].replace(/^\d{4}-\d\d-\d\dT[\d:.]+Z\s*/, '');
      if (/^(error|warning|Checking|Compiling|Finished)/.test(next)) break;
      block.push(next);
    }
    blocks.push(block.join('\n'));
  }
  return blocks;
}

async function main() {
  const args = process.argv.slice(2);
  const asJson = args.includes('--json');
  const runIdx = args.indexOf('--run');
  let runId = runIdx >= 0 ? args[runIdx + 1] : null;

  if (!runId) {
    const list = await api(`/repos/${REPO}/actions/runs?per_page=5`);
    const runs = JSON.parse(list.buf.toString()).workflow_runs || [];
    const failed = runs.find((r) => r.status === 'completed' && r.conclusion !== 'success');
    if (!failed) {
      const running = runs.find((r) => r.status !== 'completed');
      if (asJson) { console.log(JSON.stringify({ state: running ? 'running' : 'green' })); }
      else if (running) { console.log(`CI 仍在运行: ${running.id} (${running.head_sha.slice(0,7)})`); }
      else { console.log('最近 5 次运行没有失败。'); }
      return 0;
    }
    runId = failed.id;
  }

  const runResp = JSON.parse((await api(`/repos/${REPO}/actions/runs/${runId}`)).buf.toString());
  const jobsResp = JSON.parse((await api(`/repos/${REPO}/actions/runs/${runId}/jobs`)).buf.toString());

  const result = {
    run: { id: runId, sha: runResp.head_sha, conclusion: runResp.conclusion, url: runResp.html_url },
    jobs: [],
    errors: [],
  };

  for (const job of jobsResp.jobs || []) {
    const failedSteps = (job.steps || []).filter((s) => s.conclusion === 'failure');
    result.jobs.push({
      name: job.name,
      conclusion: job.conclusion,
      failedSteps: failedSteps.map((s) => `${s.number}. ${s.name}`),
    });
    if (job.conclusion !== 'failure') continue;

    const logResp = await api(`/repos/${REPO}/actions/jobs/${job.id}/logs`, 5);
    if (logResp.status !== 200) {
      // A failed log download used to be skipped silently, which made the
      // script look like "no errors found" for a job that plainly failed.
      result.errors.push({
        job: job.name,
        text: `(日志下载失败 HTTP ${logResp.status}，需要用有 repo scope 的 token；` +
          `或到网页看: ${result.run.url})`,
      });
      continue;
    }
    const log = unzipOrText(logResp.buf);
    const blocks = extractErrors(log);
    if (!blocks.length) {
      // Not every failure is a rustc error (could be fmt, clippy, or a
      // missing file). Point at the last lines so the cause is visible.
      const tail = log.split(/\r?\n/).slice(-15).join('\n');
      result.errors.push({ job: job.name, text: '(未匹配到 rustc 错误，日志末尾如下)\n' + tail });
      continue;
    }
    for (const block of blocks) {
      result.errors.push({ job: job.name, text: block });
    }
  }

  if (asJson) {
    console.log(JSON.stringify(result, null, 2));
    return result.errors.length ? 1 : 0;
  }

  console.log(`run ${result.run.id}  ${result.run.sha.slice(0, 7)}  ${result.run.conclusion}`);
  console.log(result.run.url);
  for (const j of result.jobs) {
    const mark = j.conclusion === 'success' ? 'OK  ' : j.conclusion === 'skipped' ? 'SKIP' : 'FAIL';
    const steps = j.failedSteps.length ? ` <- ${j.failedSteps.join(', ')}` : '';
    console.log(`  [${mark}] ${j.name}${steps}`);
  }

  if (!result.errors.length) {
    console.log('\n没有提取到编译错误（可能是脚本或环境失败，去网页看）。');
    return 1;
  }
  console.log(`\n发现 ${result.errors.length} 处编译错误：\n`);
  result.errors.forEach((e, i) => {
    console.log(`--- [${i + 1}] ${e.job} ---`);
    console.log(e.text);
    console.log('');
  });
  return 1;
}

main().then((code) => process.exit(code)).catch((e) => {
  console.error('ci-doctor 失败:', e.message);
  process.exit(2);
});
