//! DSH 本机接口的极简客户端。
//! 守护用它问“有没有 AI 正在工作”，以只读身份连接（不声明 interactions），不会收到批准请求；
//! 窗口的控制台用 `answerer` 以“能回答”的身份连接，才能替用户回答批准。

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

pub struct HostApi {
    host: String,
    cookie: String,
    next_id: u64,
}

/// 本机接口调用失败的原因。
#[derive(Debug, PartialEq)]
pub enum CallError {
    /// 连不上，或者回应不完整、看不懂。
    Transport(String),
    /// HTTP 状态不是 200，比如登录失效（401）或者没有这个接口（404）。
    Status(u16),
    /// 接口回应了失败，带 DSH 给的错误代码。
    Failed(String),
}

struct Response {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Response {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(key, _)| key.eq_ignore_ascii_case(name)).map(|(_, value)| value.as_str())
    }
}

/// 从 `http://127.0.0.1:3080/?token=…` 取出主机和令牌。
pub fn split_url(url: &str) -> Option<(String, String)> {
    let rest = url.strip_prefix("http://")?;
    let host = rest.split(['/', '?']).next()?.to_string();
    let query = rest.split_once('?')?.1;
    let token = query.split('&').find_map(|part| part.strip_prefix("token="))?;
    (!host.is_empty() && !token.is_empty()).then(|| (host, token.to_string()))
}

impl HostApi {
    pub fn connect(url: &str, timeout: Duration) -> Result<HostApi, String> {
        HostApi::login(url, "", timeout)
    }

    /// 能回答批准和提问的身份。这个身份要配一条 WebSocket（见 `ws`），连接断开后它就作废。
    pub fn answerer(url: &str, timeout: Duration) -> Result<HostApi, String> {
        HostApi::login(url, "&interactions=answer", timeout)
    }

    fn login(url: &str, extra: &str, timeout: Duration) -> Result<HostApi, String> {
        let (host, token) = split_url(url).ok_or(t!("链接里没有令牌"))?;
        let request =
            format!("GET /connect?token={token}{extra} HTTP/1.1\r\nHost: {host}\r\nOrigin: http://{host}\r\nConnection: close\r\n\r\n");
        let response = send(&host, request.as_bytes(), timeout)?;
        let cookie = response
            .header("set-cookie")
            .and_then(|value| value.split(';').next())
            .ok_or_else(|| t!("登录本机接口失败（HTTP {status}）", status = response.status))?
            .to_string();
        Ok(HostApi { host, cookie, next_id: 0 })
    }

    pub fn host(&self) -> &str {
        &self.host
    }

    pub fn cookie(&self) -> &str {
        &self.cookie
    }

    pub fn call(&mut self, method: &str, args: Value, timeout: Duration) -> Result<Value, String> {
        self.request(method, args, timeout).map_err(|e| match e {
            CallError::Transport(text) => text,
            CallError::Status(status) => t!("{method} 返回 HTTP {status}", method = method, status = status),
            CallError::Failed(code) => t!("{method} 失败：{code}", method = method, code = code),
        })
    }

    /// 和 `call` 一样，出错时分清是连不上、HTTP 状态不对，还是接口自己报错。
    pub fn request(&mut self, method: &str, args: Value, timeout: Duration) -> Result<Value, CallError> {
        self.next_id += 1;
        let body = json!({
            "type": "client-request",
            "rpcId": format!("harness-{}-{}", std::process::id(), self.next_id),
            "method": method,
            "payload": { "args": args },
        })
        .to_string();
        let request = format!(
            "POST /api/{method} HTTP/1.1\r\nHost: {0}\r\nOrigin: http://{0}\r\nCookie: {1}\r\nContent-Type: application/json\r\nContent-Length: {2}\r\nConnection: close\r\n\r\n{body}",
            self.host,
            self.cookie,
            body.len()
        );
        let response = send(&self.host, request.as_bytes(), timeout).map_err(CallError::Transport)?;
        if response.status != 200 {
            return Err(CallError::Status(response.status));
        }
        let mut reply: Value =
            serde_json::from_slice(&response.body).map_err(|e| CallError::Transport(t!("{method} 的返回内容无法解析：{e}", method = method, e = e)))?;
        let mut result = reply["result"].take();
        if result["ok"] == json!(true) {
            Ok(result["value"].take())
        } else {
            Err(CallError::Failed(result["error"]["code"].as_str().unwrap_or(t!("未知原因")).to_string()))
        }
    }

    /// 正在工作的会话数量。
    pub fn running_sessions(&mut self, timeout: Duration) -> Result<u32, String> {
        Ok(self.sessions(timeout)?.iter().filter(|item| item["running"] == json!(true)).count() as u32)
    }

    /// 全部会话的概要（不含对话内容）。
    pub fn sessions(&mut self, timeout: Duration) -> Result<Vec<Value>, String> {
        let mut list = self.call("session/list", json!({ "_request": {} }), timeout)?;
        match list["items"].take() {
            Value::Array(items) => Ok(items),
            _ => Err(t!("会话列表格式和预期不同").into()),
        }
    }
}

fn send(host: &str, request: &[u8], timeout: Duration) -> Result<Response, String> {
    const LIMIT: usize = 64 << 20;
    let fail = |e: std::io::Error| t!("连接本机接口失败：{e}", e = e);
    let address: SocketAddr = host.parse().map_err(|_| t!("地址无效：{host}", host = host))?;
    let deadline = Instant::now() + timeout;
    let mut stream = TcpStream::connect_timeout(&address, timeout).map_err(fail)?;
    stream.set_write_timeout(Some(timeout)).map_err(fail)?;
    stream.write_all(request).map_err(fail)?;

    let mut data = Vec::new();
    let mut chunk = [0u8; 16384];
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(t!("本机接口没有在限定时间内回应").into());
        }
        stream.set_read_timeout(Some(left)).map_err(fail)?;
        match stream.read(&mut chunk).map_err(fail)? {
            0 => break,
            n => data.extend_from_slice(&chunk[..n]),
        }
        if data.len() > LIMIT {
            return Err(t!("本机接口返回的内容过大").into());
        }
    }
    parse(&data).ok_or_else(|| t!("本机接口的回应格式不对").into())
}

fn parse(data: &[u8]) -> Option<Response> {
    let split = data.windows(4).position(|w| w == b"\r\n\r\n")?;
    let head = std::str::from_utf8(&data[..split]).ok()?;
    let mut lines = head.split("\r\n");
    let status = lines.next()?.split(' ').nth(1)?.parse().ok()?;
    let headers: Vec<(String, String)> =
        lines.filter_map(|line| line.split_once(':').map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))).collect();
    let mut response = Response { status, headers, body: data[split + 4..].to_vec() };
    if response.header("transfer-encoding").is_some_and(|v| v.eq_ignore_ascii_case("chunked")) {
        response.body = unchunk(&response.body)?;
    }
    Some(response)
}

fn unchunk(mut data: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    loop {
        let end = data.windows(2).position(|w| w == b"\r\n")?;
        let size = std::str::from_utf8(&data[..end]).ok()?.split(';').next()?.trim();
        let size = usize::from_str_radix(size, 16).ok()?;
        data = &data[end + 2..];
        if size == 0 {
            return Some(out);
        }
        out.extend_from_slice(data.get(..size)?);
        data = data.get(size + 2..)?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_url() {
        assert_eq!(split_url("http://127.0.0.1:3080/?token=aB-_9"), Some(("127.0.0.1:3080".into(), "aB-_9".into())));
        assert_eq!(split_url("http://127.0.0.1:3080/"), None);
        assert_eq!(split_url("https://example.com/?token=x"), None);
    }

    #[test]
    fn decodes_chunked_body() {
        let raw = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nSet-Cookie: a=b; Path=/\r\n\r\n4\r\nWiki\r\n5;x=1\r\npedia\r\n0\r\n\r\n";
        let response = parse(raw).unwrap();
        assert_eq!(response.status, 200);
        assert_eq!(response.header("SET-COOKIE"), Some("a=b; Path=/"));
        assert_eq!(response.body, b"Wikipedia");
    }
}
