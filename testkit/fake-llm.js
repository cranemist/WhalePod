// 假的 OpenAI 兼容模型服务，只给隔离测试用（用法见 drive.js 开头）：
// 用户消息里带“提问”就调用 ask_user_question，否则调用 pwsh 并要求越出沙箱，让 DSH 发出批准请求；
// 拿到工具结果后回一句话结束。没带工具的请求（比如起会话标题）回“批准测试”。
// 日志和收到的工具列表写在系统临时目录：fake-llm.log、fake-llm-tools.json。
const http = require('http');
const fs = require('fs');
const os = require('os');
const path = require('path');

const PORT = Number(process.argv[2] || 3199);
const LOG = path.join(os.tmpdir(), 'fake-llm.log');
const TOOLS = path.join(os.tmpdir(), 'fake-llm-tools.json');
const log = (line) => fs.appendFileSync(LOG, `${new Date().toISOString()} ${line}\n`);

function chunk(res, delta, finish) {
  const body = { id: 'fake', object: 'chat.completion.chunk', created: 0, model: 'fake-model', choices: [{ index: 0, delta, finish_reason: finish ?? null }] };
  res.write(`data: ${JSON.stringify(body)}\n\n`);
}

function finish(res) {
  res.write(`data: ${JSON.stringify({ id: 'fake', object: 'chat.completion.chunk', created: 0, model: 'fake-model', choices: [], usage: { prompt_tokens: 10, completion_tokens: 5, total_tokens: 15 } })}\n\n`);
  res.write('data: [DONE]\n\n');
  res.end();
}

function text(res, words) {
  chunk(res, { role: 'assistant', content: '' });
  for (const piece of words) chunk(res, { content: piece });
  chunk(res, {}, 'stop');
  finish(res);
}

// 按工具的参数说明凑出一份参数：命令类字段填一条无害的命令
function argumentsFor(tool) {
  const schema = tool.function?.parameters ?? {};
  const props = schema.properties ?? {};
  const args = {};
  for (const name of schema.required ?? Object.keys(props)) {
    const type = props[name]?.type;
    if (/command|cmd|script/i.test(name)) args[name] = 'echo hello-from-fake-model';
    else if (/desc|reason|title|summary/i.test(name)) args[name] = '测试批准流程';
    else if (type === 'number' || type === 'integer') args[name] = 10000;
    else if (type === 'boolean') args[name] = false;
    else if (type === 'array') args[name] = [];
    else if (type === 'string') args[name] = '';
  }
  return args;
}

http
  .createServer((req, res) => {
    if (req.method === 'GET' && req.url.endsWith('/models')) {
      res.writeHead(200, { 'content-type': 'application/json' });
      res.end(JSON.stringify({ object: 'list', data: [{ id: 'fake-model', object: 'model', owned_by: 'test' }] }));
      return;
    }
    let raw = '';
    req.on('data', (d) => (raw += d));
    req.on('end', () => {
      let body = {};
      try {
        body = JSON.parse(raw || '{}');
      } catch {}
      const tools = body.tools ?? [];
      const messages = body.messages ?? [];
      const last = messages[messages.length - 1];
      log(`${req.method} ${req.url} tools=${tools.length} last=${last?.role}`);
      if (tools.length && !fs.existsSync(TOOLS)) fs.writeFileSync(TOOLS, JSON.stringify(tools, null, 2));
      res.writeHead(200, { 'content-type': 'text/event-stream', 'cache-control': 'no-cache', connection: 'keep-alive' });
      if (!tools.length) return text(res, ['批准', '测试']);
      if (last?.role === 'tool') return text(res, ['命令', '已经', '执行', '完了。']);
      // 用户消息里带“提问”就问一个问题，否则运行一条无害的命令
      // DSH 会在用户消息旁边加系统提示，所以把所有用户消息都看一遍
      const userText = JSON.stringify(messages.filter((m) => m.role === 'user').map((m) => m.content));
      const wanted = userText.includes('提问') ? /^ask_user_question$/ : /^(pwsh|powershell|shell|bash)$/i;
      const tool = tools.find((t) => wanted.test(t.function?.name ?? '')) ?? tools[0];
      const name = tool.function?.name;
      const args =
        name === 'ask_user_question'
          ? { questions: [{ id: 'q1', question: '要不要继续下一步？', options: [{ label: '继续' }, { label: '先停下' }] }] }
          : {
              ...argumentsFor(tool),
              description: '测试批准流程',
              command: 'Write-Output hello-from-fake-model',
              // 要求越出沙箱，DSH 才会找人批准
              sandbox_permissions: 'danger-full-access',
              justification: '测试控制台的批准弹窗',
            };
      log(`tool=${name} schema=${JSON.stringify(tool.function?.parameters ?? {}).slice(0, 600)}`);
      log(`names=${tools.map((t) => t.function?.name).join(',')}`);
      chunk(res, { role: 'assistant', content: null, tool_calls: [{ index: 0, id: `call_${Date.now()}`, type: 'function', function: { name, arguments: '' } }] });
      chunk(res, { tool_calls: [{ index: 0, function: { arguments: JSON.stringify(args) } }] });
      chunk(res, {}, 'tool_calls');
      finish(res);
    });
  })
  .listen(PORT, '127.0.0.1', () => log(`listening ${PORT}`));
