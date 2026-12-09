//! 窗口和守护之间的命名管道：一行请求，一行回应，都是 JSON。
//! 管道只允许当前用户和系统访问，因为里面会传带令牌的链接。

use std::fs::{File, OpenOptions};
use std::io::{self, BufRead, BufReader, Write};
use std::os::windows::io::FromRawHandle;

use serde_json::Value;
use windows::core::{Owned, HSTRING, PWSTR};
use windows::Win32::Foundation::{LocalFree, ERROR_PIPE_CONNECTED, HANDLE, HLOCAL, INVALID_HANDLE_VALUE};
use windows::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows::Win32::Security::{GetTokenInformation, TokenUser, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER};
use windows::Win32::Storage::FileSystem::{FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT,
};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

/// 管道的访问控制。描述符要和管道一起存活，所以放在一个结构里。
pub struct PrivateAccess {
    descriptor: PSECURITY_DESCRIPTOR,
}

// 描述符建好后只读，换线程使用没有问题
unsafe impl Send for PrivateAccess {}

impl PrivateAccess {
    pub fn new() -> windows::core::Result<PrivateAccess> {
        let sddl = HSTRING::from(format!("D:P(A;;GA;;;SY)(A;;GA;;;{})", current_user_sid()?));
        let mut descriptor = PSECURITY_DESCRIPTOR::default();
        unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(&sddl, SDDL_REVISION_1, &mut descriptor, None)? };
        Ok(PrivateAccess { descriptor })
    }

    fn attributes(&self) -> SECURITY_ATTRIBUTES {
        SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: self.descriptor.0,
            bInheritHandle: false.into(),
        }
    }
}

impl Drop for PrivateAccess {
    fn drop(&mut self) {
        unsafe { LocalFree(Some(HLOCAL(self.descriptor.0))) };
    }
}

fn current_user_sid() -> windows::core::Result<String> {
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token)?;
        let token = Owned::new(token);
        let mut size = 0u32;
        let _ = GetTokenInformation(*token, TokenUser, None, 0, &mut size);
        let mut buffer = vec![0usize; (size as usize).div_ceil(std::mem::size_of::<usize>())];
        GetTokenInformation(*token, TokenUser, Some(buffer.as_mut_ptr().cast()), size, &mut size)?;
        let user = &*(buffer.as_ptr() as *const TOKEN_USER);
        let mut text = PWSTR::null();
        ConvertSidToStringSidW(user.User.Sid, &mut text)?;
        let sid = text.to_string().unwrap_or_default();
        LocalFree(Some(HLOCAL(text.0.cast())));
        Ok(sid)
    }
}

/// 建一个管道实例。`first` 为真时要求之前没有人占用这个名字。
pub fn create_pipe(name: &str, access: &PrivateAccess, first: bool, instances: u32) -> windows::core::Result<File> {
    let mut mode = PIPE_ACCESS_DUPLEX;
    if first {
        mode |= FILE_FLAG_FIRST_PIPE_INSTANCE;
    }
    unsafe {
        let handle = CreateNamedPipeW(
            &HSTRING::from(name),
            mode,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            instances,
            1 << 16,
            1 << 16,
            0,
            Some(&access.attributes()),
        );
        if handle == INVALID_HANDLE_VALUE {
            return Err(windows::core::Error::from_win32());
        }
        Ok(File::from_raw_handle(handle.0))
    }
}

/// 阻塞到有人连上来。
pub fn accept(pipe: &File) -> windows::core::Result<()> {
    use std::os::windows::io::AsRawHandle;
    match unsafe { ConnectNamedPipe(HANDLE(pipe.as_raw_handle()), None) } {
        Err(e) if e.code() == ERROR_PIPE_CONNECTED.to_hresult() => Ok(()),
        result => result,
    }
}

pub struct Connection {
    stream: BufReader<File>,
}

impl Connection {
    pub fn new(file: File) -> Connection {
        Connection { stream: BufReader::new(file) }
    }

    pub fn read(&mut self) -> io::Result<Option<Value>> {
        let mut line = String::new();
        if self.stream.read_line(&mut line)? == 0 {
            return Ok(None);
        }
        serde_json::from_str(&line).map(Some).map_err(io::Error::other)
    }

    pub fn write(&mut self, value: &Value) -> io::Result<()> {
        let mut line = value.to_string();
        line.push('\n');
        self.stream.get_mut().write_all(line.as_bytes())
    }

    /// 客户端用：发一个请求并等回应。
    pub fn ask(&mut self, request: &Value) -> io::Result<Value> {
        self.write(request)?;
        self.read()?.ok_or_else(|| io::ErrorKind::UnexpectedEof.into())
    }
}

pub fn connect(name: &str) -> io::Result<Connection> {
    const PIPE_BUSY: i32 = 231;
    let mut tries = 0;
    loop {
        match OpenOptions::new().read(true).write(true).open(name) {
            Ok(file) => return Ok(Connection::new(file)),
            Err(e) if e.raw_os_error() == Some(PIPE_BUSY) && tries < 20 => {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            Err(e) => return Err(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use windows::Win32::System::Pipes::PIPE_UNLIMITED_INSTANCES;

    #[test]
    fn round_trip_and_disconnect() {
        let name = format!("\\\\.\\pipe\\DeepSeekHarness.Test.{}", std::process::id());
        let access = PrivateAccess::new().unwrap();
        let pipe = create_pipe(&name, &access, true, PIPE_UNLIMITED_INSTANCES).unwrap();
        let server = std::thread::spawn(move || {
            accept(&pipe).unwrap();
            let mut connection = Connection::new(pipe);
            while let Ok(Some(request)) = connection.read() {
                connection.write(&json!({ "echo": request["text"] })).unwrap();
            }
        });
        let mut client = connect(&name).unwrap();
        assert_eq!(client.ask(&json!({ "text": "中文\n换行" })).unwrap()["echo"], "中文\n换行");
        assert_eq!(client.ask(&json!({ "text": 2 })).unwrap()["echo"], 2);
        drop(client);
        server.join().unwrap();
    }
}
