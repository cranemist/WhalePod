// 只给隔离测试用：本机假 DeepSeek 开放平台，让隔离实例的账号插件（deepseek-account）查到假余额。
// 绝不要让正式实例（3080、~/.dsh）连它。令牌不打印，只记“带没带令牌”。
//
// 搭法（在隔离 DSH_HOME 里）：
// 1. profiles\web\cordis.patch.yml 加：
//    - id: deepseek-account
//      config: { platformOrigin: "http://127.0.0.1:3197", harnessOrigin: "http://127.0.0.1:3197",
//                inferenceOrigin: "http://127.0.0.1:3197", allowLoopbackHttp: true }
//    - id: llm-deepseek-account
//      config: { baseURL: "http://127.0.0.1:3197/anthropic" }
// 2. .credentials.yaml 的 records 里加（issuer 必须和 platformOrigin 一样，否则启动时会被删掉）：
//    deepseek-account-platform/default: { kind: grant, payload: { version: 1, token: fake-…, issuer: "http://127.0.0.1:3197" } }
// 3. node fake-platform.js 3197
//
// 余额：第一次查是起始值，以后每查一次充值余额少 STEP（模拟在用 API）。
// 控制地址（只在本机）：
//   /__topup?amount=50   充值
//   /__usd?balance=5     加一个美元钱包（0 表示去掉）
//   /__fail?on=1         余额接口返回 500（插件报“查询失败”），on=0 恢复
//   /__expire            下一次账号请求返回 401（插件会当作登录过期并删掉凭据）
//   /__state             看当前假余额
const http = require('http');

const PORT = Number(process.argv[2] || 3197);
const STEP = 0.37;

const state = {
    cny: 86.52,
    bonus: 10,
    usd: 0,
    calls: 0,
    fail: false,
    expire: false,
};

function money(value) {
    return (Math.round(value * 100) / 100).toFixed(2);
}

function envelope(data) {
    return { code: 0, msg: '', data: { biz_code: 0, biz_msg: '', biz_data: data } };
}

function send(res, status, body) {
    const text = JSON.stringify(body);
    res.writeHead(status, { 'content-type': 'application/json; charset=utf-8', 'content-length': Buffer.byteLength(text) });
    res.end(text);
}

function log(line) {
    const now = new Date().toTimeString().slice(0, 8);
    console.log(`${now} ${line}`);
}

const server = http.createServer((req, res) => {
    const url = new URL(req.url, `http://127.0.0.1:${PORT}`);
    const token = req.headers['x-dsh-auth-token'];
    const path = url.pathname;
    log(`${req.method} ${path}${token ? '（带令牌）' : ''}`);

    // ---------- 控制地址 ----------
    if (path === '/__topup') {
        state.cny += Number(url.searchParams.get('amount') || 50);
        return send(res, 200, { cny: money(state.cny) });
    }
    if (path === '/__usd') {
        state.usd = Number(url.searchParams.get('balance') || 0);
        return send(res, 200, { usd: money(state.usd) });
    }
    if (path === '/__fail') {
        state.fail = url.searchParams.get('on') !== '0';
        return send(res, 200, { fail: state.fail });
    }
    if (path === '/__expire') {
        state.expire = true;
        return send(res, 200, { expire: true });
    }
    if (path === '/__state') {
        return send(res, 200, { cny: money(state.cny), bonus: money(state.bonus), usd: money(state.usd), calls: state.calls, fail: state.fail });
    }

    // ---------- 账号接口 ----------
    const account = path.startsWith('/api/v0/users/') || path.startsWith('/auth-api/v0/users/');
    if (account && !token) {
        return send(res, 401, { code: 40003, msg: 'missing token', data: null });
    }
    if (account && state.expire) {
        state.expire = false;
        return send(res, 401, { code: 40003, msg: 'token expired', data: null });
    }
    if (path === '/api/v0/users/get_user_summary') {
        if (state.fail) return send(res, 500, { code: 500, msg: 'fake failure', data: null });
        if (state.calls > 0) state.cny = Math.max(0, state.cny - STEP);
        state.calls += 1;
        const normal = [{ currency: 'CNY', balance: money(state.cny) }];
        if (state.usd > 0) normal.push({ currency: 'USD', balance: money(state.usd) });
        return send(res, 200, envelope({
            normal_wallets: normal,
            bonus_wallets: [{ currency: 'CNY', balance: money(state.bonus) }],
        }));
    }
    if (path === '/auth-api/v0/users/current') {
        return send(res, 200, envelope({
            id: 'fake-user-0001',
            email: 'tester@example.com',
            id_profile: { name: '测试账号', picture: null },
        }));
    }
    if (path === '/api/v0/users/notifications/list') {
        return send(res, 200, envelope({ next_poll_after: 3600, notifications: [] }));
    }
    if (path === '/auth-api/v0/users/logout') {
        return send(res, 200, envelope({}));
    }
    // 模型列表：给一个空列表，账号模型这次不测
    if (path === '/models') {
        return send(res, 200, { object: 'list', data: [] });
    }
    send(res, 404, { code: 404, msg: 'not found', data: null });
});

server.listen(PORT, '127.0.0.1', () => log(`假开放平台在 http://127.0.0.1:${PORT}`));
