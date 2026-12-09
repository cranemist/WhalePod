//! 最小的 WebSocket 客户端，只用来连本机 DSH 的事件通道：明文、只收发文字消息，
//! 后端定时发来的心跳由这里自动回应。不声明压缩扩展，后端就不会压缩。

use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// 单条消息的上限，防止异常数据把内存撑爆。
const LIMIT: usize = 32 << 20;

pub struct Socket {
    stream: TcpStream,
    /// 收到但还没拆成帧的字节。
    pending: Vec<u8>,
    /// 分成几帧发来的消息，先攒在这里。
    message: Vec<u8>,
    seed: u64,
}

pub enum Received {
    Text(String),
    Closed,
}

fn invalid(text: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, text.to_string())
}

impl Socket {
    /// 发起握手。`host` 形如 `127.0.0.1:3080`，`cookie` 形如 `名字=值`。
    pub fn connect(host: &str, path: &str, cookie: &str, timeout: Duration) -> io::Result<Socket> {
        let address: SocketAddr = host.parse().map_err(|_| invalid(t!("地址无效")))?;
        let mut stream = TcpStream::connect_timeout(&address, timeout)?;
        stream.set_nodelay(true)?;
        stream.set_write_timeout(Some(timeout))?;
        let mut seed = seed();
        let key: Vec<u8> = (0..2).flat_map(|_| next(&mut seed).to_le_bytes()).collect();
        let request = format!(
            "GET {path} HTTP/1.1\r\nHost: {host}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {}\r\nSec-WebSocket-Version: 13\r\nCookie: {cookie}\r\n\r\n",
            base64(&key)
        );
        stream.write_all(request.as_bytes())?;

        let deadline = Instant::now() + timeout;
        let mut data = Vec::new();
        let head = loop {
            if let Some(end) = data.windows(4).position(|w| w == b"\r\n\r\n") {
                break end;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() || data.len() > 64 << 10 {
                return Err(io::Error::new(io::ErrorKind::TimedOut, t!("握手没有完成")));
            }
            stream.set_read_timeout(Some(left))?;
            let mut chunk = [0u8; 4096];
            match stream.read(&mut chunk)? {
                0 => return Err(invalid(t!("握手时连接被关闭"))),
                n => data.extend_from_slice(&chunk[..n]),
            }
        };
        let status = String::from_utf8_lossy(&data[..head]).lines().next().unwrap_or_default().to_string();
        if status.split(' ').nth(1) != Some("101") {
            return Err(invalid(&t!("后端拒绝了连接（{status}）", status = status)));
        }
        Ok(Socket { stream, pending: data[head + 4..].to_vec(), message: Vec::new(), seed })
    }

    pub fn send_text(&mut self, text: &str) -> io::Result<()> {
        self.send(0x1, text.as_bytes())
    }

    fn send(&mut self, opcode: u8, payload: &[u8]) -> io::Result<()> {
        let mut frame = Vec::with_capacity(payload.len() + 14);
        frame.push(0x80 | opcode);
        // 客户端发出的帧必须加掩码
        match payload.len() {
            n if n < 126 => frame.push(0x80 | n as u8),
            n if n <= 0xffff => {
                frame.push(0x80 | 126);
                frame.extend_from_slice(&(n as u16).to_be_bytes());
            }
            n => {
                frame.push(0x80 | 127);
                frame.extend_from_slice(&(n as u64).to_be_bytes());
            }
        }
        let mask = (next(&mut self.seed) as u32).to_le_bytes();
        frame.extend_from_slice(&mask);
        frame.extend(payload.iter().enumerate().map(|(i, byte)| byte ^ mask[i % 4]));
        self.stream.write_all(&frame)
    }

    /// 等下一条文字消息，最多等 `wait`，超时返回 `Ok(None)`。等待期间顺手回应心跳。
    pub fn receive(&mut self, wait: Duration) -> io::Result<Option<Received>> {
        let deadline = Instant::now() + wait;
        loop {
            while let Some(frame) = take_frame(&mut self.pending)? {
                match frame.opcode {
                    0x0..=0x2 => {
                        self.message.extend_from_slice(&frame.payload);
                        if self.message.len() > LIMIT {
                            return Err(invalid(t!("消息过大")));
                        }
                        if frame.fin {
                            let data = std::mem::take(&mut self.message);
                            return Ok(Some(Received::Text(String::from_utf8_lossy(&data).into_owned())));
                        }
                    }
                    0x8 => {
                        let code = &frame.payload[..frame.payload.len().min(2)];
                        let _ = self.send(0x8, code);
                        return Ok(Some(Received::Closed));
                    }
                    0x9 => self.send(0xA, &frame.payload)?,
                    0xA => {}
                    _ => return Err(invalid(t!("未知的帧类型"))),
                }
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(None);
            }
            self.stream.set_read_timeout(Some(left.max(Duration::from_millis(1))))?;
            let mut chunk = [0u8; 16384];
            match self.stream.read(&mut chunk) {
                Ok(0) => return Ok(Some(Received::Closed)),
                Ok(n) => self.pending.extend_from_slice(&chunk[..n]),
                Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => return Ok(None),
                Err(e) => return Err(e),
            }
        }
    }
}

struct Frame {
    fin: bool,
    opcode: u8,
    payload: Vec<u8>,
}

/// 从缓冲区开头取出一整帧；数据还不够就返回 `None`。
fn take_frame(data: &mut Vec<u8>) -> io::Result<Option<Frame>> {
    if data.len() < 2 {
        return Ok(None);
    }
    let (fin, opcode, masked) = (data[0] & 0x80 != 0, data[0] & 0x0f, data[1] & 0x80 != 0);
    if data[0] & 0x70 != 0 {
        return Err(invalid(t!("收到了没有协商过的扩展帧")));
    }
    let (length, mut at) = match data[1] & 0x7f {
        126 if data.len() >= 4 => (u16::from_be_bytes([data[2], data[3]]) as u64, 4),
        127 if data.len() >= 10 => (u64::from_be_bytes(data[2..10].try_into().unwrap_or_default()), 10),
        126 | 127 => return Ok(None),
        n => (n as u64, 2),
    };
    if length > LIMIT as u64 {
        return Err(invalid(t!("消息过大")));
    }
    let mask = if masked {
        if data.len() < at + 4 {
            return Ok(None);
        }
        at += 4;
        Some([data[at - 4], data[at - 3], data[at - 2], data[at - 1]])
    } else {
        None
    };
    let end = at + length as usize;
    if data.len() < end {
        return Ok(None);
    }
    let mut payload = data[at..end].to_vec();
    if let Some(mask) = mask {
        payload.iter_mut().enumerate().for_each(|(i, byte)| *byte ^= mask[i % 4]);
    }
    data.drain(..end);
    Ok(Some(Frame { fin, opcode, payload }))
}

fn seed() -> u64 {
    let time = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(1);
    let stack = &time as *const u64 as u64;
    (time ^ (std::process::id() as u64) << 32 ^ stack.rotate_left(17)) | 1
}

/// xorshift64*：掩码只要不好猜，不需要密码学强度。
fn next(state: &mut u64) -> u64 {
    let mut x = *state;
    x ^= x >> 12;
    x ^= x << 25;
    x ^= x >> 27;
    *state = x;
    x.wrapping_mul(0x2545_f491_4f6c_dd1d)
}

fn base64(data: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in data.chunks(3) {
        let bytes = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = (bytes[0] as u32) << 16 | (bytes[1] as u32) << 8 | bytes[2] as u32;
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(TABLE[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_base64() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
    }

    #[test]
    fn splits_frames() {
        // 一条未加掩码的文字帧 "hi"，后面跟着半帧
        let mut data = vec![0x81, 0x02, b'h', b'i', 0x81, 0x05, b'a'];
        let frame = take_frame(&mut data).unwrap().unwrap();
        assert!(frame.fin);
        assert_eq!(frame.opcode, 1);
        assert_eq!(frame.payload, b"hi");
        assert!(take_frame(&mut data).unwrap().is_none());
        assert_eq!(data.len(), 3);
        // 16 位长度
        let mut long = vec![0x82, 126, 0x01, 0x00];
        long.extend(std::iter::repeat_n(7u8, 256));
        assert_eq!(take_frame(&mut long).unwrap().unwrap().payload.len(), 256);
    }

    #[test]
    fn unmasks_frames() {
        let mask = [1u8, 2, 3, 4];
        let text = b"abcde";
        let mut data = vec![0x81, 0x80 | 5];
        data.extend_from_slice(&mask);
        data.extend(text.iter().enumerate().map(|(i, b)| b ^ mask[i % 4]));
        assert_eq!(take_frame(&mut data).unwrap().unwrap().payload, text);
    }
}
