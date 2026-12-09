// 只给隔离测试用：通过隔离实例（t21）的后端接口建会话、选假模型、发消息。
// 令牌从守护进程的管道里取，只在内存里用，不打印。绝不要对正式实例（3080、~/.dsh）用。
//
// 搭隔离实例（目录都放在临时文件夹里）：
// 1. 程序目录：复制 target\release 的 harness-window.exe 为“WhalePod.exe”、dsh-guard.exe 到 core\，
//    在隔离的数据目录里放 config.json：{"port": 3191, "checkUpdates": false, "workspace": "<工作目录>"}
// 2. 隔离的 DSH_HOME 里 profiles\web\cordis.patch.yml 写：
//    - id: llm-pi-ai
//      config: { providers: { fake: { apiKeyEnv: FAKE_API_KEY, api: openai-completions,
//                baseURL: "http://127.0.0.1:3199/v1", models: [{ id: fake-model }] } } }
// 3. node fake-llm.js 3199
// 4. 带环境变量启动窗口：DSH_HARNESS_INSTANCE=t21、DSH_HARNESS_DATA、DSH_HARNESS_WINDOW=x,y,宽,高（不抢焦点）、
//    DSH_HOME、DSH_AGENTS_HOME、DSH_TELEMETRY_DISABLED=1、FAKE_API_KEY=fake
// 5. 截图 shot.ps1，点窗口 ui.ps1（click / middle / pick 弹窗选项 / key / close），点网页 webclick.ps1。
//
// 用法：node drive.js new "消息"    建会话、选假模型并发消息（带“提问”二字时 AI 会提问，否则请求批准命令）
//       node drive.js prompt <会话> "消息"
//       node drive.js list | events <会话> | cancel <会话>
//       node drive.js edge    用无界面 Edge 打开页面（测“浏览器里开着页面时不弹”）。用完结束浏览器主进程：
//                             命令行里带 dsh-test-edge-t21、不带 --type= 的那个 msedge.exe，再删掉配置目录
const net = require('net');
const http = require('http');
const crypto = require('crypto');

const INSTANCE = 't21';

function askGuard(session) {
  return new Promise((resolve, reject) => {
    const socket = net.connect(`\\\\.\\pipe\\DeepSeekHarness.Guard.s${session}.${INSTANCE}`);
    let data = '';
    socket.on('connect', () => socket.write(JSON.stringify({ cmd: 'state', since: 0 }) + '\n'));
    socket.on('data', (chunk) => {
      data += chunk;
      const end = data.indexOf('\n');
      if (end >= 0) {
        socket.end();
        resolve(JSON.parse(data.slice(0, end)));
      }
    });
    socket.on('error', reject);
  });
}

async function backendUrl() {
  for (let session = 0; session < 10; session++) {
    try {
      const state = await askGuard(session);
      if (state.url) return state.url;
    } catch {}
  }
  throw new Error('找不到 t21 的守护进程，或者后端还没就绪');
}

function request(host, method, path, headers, body) {
  return new Promise((resolve, reject) => {
    const [hostname, port] = host.split(':');
    const req = http.request({ hostname, port: Number(port), method, path, headers: { Host: host, Origin: `http://${host}`, ...headers } }, (res) => {
      let text = '';
      res.on('data', (d) => (text += d));
      res.on('end', () => resolve({ status: res.statusCode, headers: res.headers, text }));
    });
    req.on('error', reject);
    if (body) req.write(body);
    req.end();
  });
}

async function login() {
  const url = new URL(await backendUrl());
  const host = url.host;
  const token = url.searchParams.get('token');
  const res = await request(host, 'GET', `/connect?token=${encodeURIComponent(token)}`, {});
  const cookie = (res.headers['set-cookie'] ?? [])[0]?.split(';')[0];
  if (!cookie) throw new Error(`登录失败，HTTP ${res.status}`);
  let next = 0;
  return async (method, args) => {
    const body = JSON.stringify({ type: 'client-request', rpcId: `drive-${process.pid}-${++next}`, method, payload: { args } });
    const res = await request(host, 'POST', `/api/${method}`, { Cookie: cookie, 'Content-Type': 'application/json', 'Content-Length': Buffer.byteLength(body) }, body);
    let reply;
    try {
      reply = JSON.parse(res.text);
    } catch {
      throw new Error(`${method}：HTTP ${res.status}，返回的不是 JSON`);
    }
    const result = reply.result ?? {};
    if (!result.ok) throw new Error(`${method} 失败：${JSON.stringify(result.error ?? reply).slice(0, 400)}`);
    return result.value;
  };
}

async function prompt(call, sessionId, text) {
  return call('session/prompt', { request: { requestId: crypto.randomUUID(), sessionId, mode: 'queue', content: [{ type: 'text', text }] } });
}

(async () => {
  const [command, ...rest] = process.argv.slice(2);
  if (command === 'edge') {
    // 用无界面的 Edge 打开隔离实例的页面，模拟“浏览器里开着 DSH 页面”。
    // 独立的配置目录，不碰你自己的 Edge；网址带令牌，只传给 Edge，不打印。
    const { spawn } = require('child_process');
    const os = require('os');
    const path = require('path');
    const edge = ['C:\\Program Files (x86)\\Microsoft\\Edge\\Application\\msedge.exe', 'C:\\Program Files\\Microsoft\\Edge\\Application\\msedge.exe'].find((p) =>
      require('fs').existsSync(p),
    );
    if (!edge) throw new Error('找不到 msedge.exe');
    const profile = path.join(os.tmpdir(), `dsh-test-edge-${INSTANCE}`);
    const child = spawn(edge, ['--headless=new', `--user-data-dir=${profile}`, '--no-first-run', '--disable-extensions', await backendUrl()], {
      detached: true,
      stdio: 'ignore',
    });
    child.unref();
    // 这个 PID 只是启动器，它会另起浏览器主进程后退出，所以不打印它
    console.log(`无界面 Edge 已启动，配置目录 ${profile}`);
    console.log('结束时按 PID 结束命令行里带这个目录、不带 --type= 的 msedge.exe（浏览器主进程），子进程会跟着退出');
    return;
  }
  const call = await login();
  if (command === 'new') {
    const created = await call('session/create', { request: {} });
    const sessionId = created.sessionId;
    console.log(`会话 ${sessionId}`);
    const selected = await call('session/selectModel', { request: { sessionId, provider: 'fake', model: 'fake-model' } });
    console.log(`模型 ${JSON.stringify(selected.selected)}`);
    console.log(`发送 ${JSON.stringify(await prompt(call, sessionId, rest[0] ?? '请运行 echo 测试'))}`);
  } else if (command === 'prompt') {
    console.log(`发送 ${JSON.stringify(await prompt(call, rest[0], rest[1] ?? '再运行一次'))}`);
  } else if (command === 'list') {
    const list = await call('session/list', { _request: {} });
    for (const item of list.items ?? []) console.log(`${item.sessionId ?? item.id} running=${item.running} title=${JSON.stringify(item.title ?? '')} keys=${Object.keys(item).join(',')}`);
  } else if (command === 'events') {
    // 测试会话里的最近事件：只列类型，带工具调用的打印出来
    const page = await call('session/events', { request: { address: { kind: 'session', sessionId: rest[0] } } });
    console.log(`keys=${Object.keys(page).join(',')}`);
    for (const event of page.records ?? page.events ?? []) {
      const text = JSON.stringify(event);
      console.log(text.includes('pwsh') || text.includes('approval') ? text.slice(0, 700) : `${event.type ?? event.kind} seq=${event.seq}`);
    }
  } else if (command === 'cancel') {
    console.log(`取消 ${JSON.stringify(await call('session/cancel', { request: { sessionId: rest[0] } }))}`);
  } else {
    console.log('用法：new "消息" | prompt <会话> "消息" | list | events <会话> | cancel <会话> | edge');
  }
})().catch((error) => {
  console.error(String(error.message ?? error));
  process.exit(1);
});
