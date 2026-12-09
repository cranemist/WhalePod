//! 启动进程、Job、内存统计和端口占用查询。

use std::collections::BTreeMap;
use std::ffi::{c_void, OsStr, OsString};
use std::fs::File;
use std::mem::size_of;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::Path;

use windows::core::{Owned, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::{
    SetHandleInformation, ERROR_ACCESS_DENIED, FILETIME, GENERIC_READ, HANDLE, HANDLE_FLAGS, HANDLE_FLAG_INHERIT, WAIT_OBJECT_0,
};
use windows::Win32::NetworkManagement::IpHelper::{
    GetExtendedTcpTable, MIB_TCPROW_OWNER_PID, MIB_TCP_STATE_ESTAB, TCP_TABLE_CLASS, TCP_TABLE_OWNER_PID_CONNECTIONS, TCP_TABLE_OWNER_PID_LISTENER,
};
use windows::Win32::Networking::WinSock::AF_INET;
use windows::Win32::Security::SECURITY_ATTRIBUTES;
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::System::JobObjects::{
    CreateJobObjectW, JobObjectBasicProcessIdList, JobObjectExtendedLimitInformation, QueryInformationJobObject,
    SetInformationJobObject, TerminateJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};
use windows::Win32::System::Pipes::CreatePipe;
use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, K32EmptyWorkingSet, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX2};
use windows::Win32::System::Threading::{
    CreateProcessW, DeleteProcThreadAttributeList, GetExitCodeProcess, GetProcessTimes, InitializeProcThreadAttributeList, OpenProcess,
    QueryFullProcessImageNameW, TerminateProcess, UpdateProcThreadAttribute, WaitForSingleObject, ABOVE_NORMAL_PRIORITY_CLASS,
    CREATE_BREAKAWAY_FROM_JOB, CREATE_NO_WINDOW, CREATE_UNICODE_ENVIRONMENT, EXTENDED_STARTUPINFO_PRESENT,
    LPPROC_THREAD_ATTRIBUTE_LIST, PROCESS_CREATION_FLAGS, PROCESS_INFORMATION, PROCESS_NAME_WIN32,
    PROCESS_QUERY_INFORMATION, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SET_QUOTA, PROCESS_TERMINATE, PROC_THREAD_ATTRIBUTE_HANDLE_LIST, PROC_THREAD_ATTRIBUTE_JOB_LIST,
    STARTF_USESHOWWINDOW, STARTF_USESTDHANDLES, STARTUPINFOEXW, STARTUPINFOW,
};

/// 一组同生共死的进程：最后一个句柄关闭时（哪怕守护是被强杀的），里面的进程全部结束，不留孤儿。
pub struct Job(Owned<HANDLE>);

// 句柄本身可以跨线程使用
unsafe impl Send for Job {}
unsafe impl Sync for Job {}

impl Job {
    pub fn new() -> windows::core::Result<Job> {
        unsafe {
            let job = Owned::new(CreateJobObjectW(None, PCWSTR::null())?);
            let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            SetInformationJobObject(
                *job,
                JobObjectExtendedLimitInformation,
                (&info as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )?;
            Ok(Job(job))
        }
    }

    pub fn terminate(&self) {
        let _ = unsafe { TerminateJobObject(*self.0, 1) };
    }

    pub fn process_ids(&self) -> Vec<u32> {
        // 结构是：总数 u32、本次返回数 u32、然后是一串 usize
        let mut buffer = vec![0usize; 1 + 2048];
        let ok = unsafe {
            QueryInformationJobObject(
                Some(*self.0),
                JobObjectBasicProcessIdList,
                buffer.as_mut_ptr().cast(),
                (buffer.len() * size_of::<usize>()) as u32,
                None,
            )
        };
        if ok.is_err() {
            return Vec::new();
        }
        let returned = (buffer[0] >> 32) as usize;
        buffer[1..].iter().take(returned).map(|id| *id as u32).collect()
    }
}

pub struct Child {
    pub pid: u32,
    pub process: OwnedHandle,
    pub stdout: File,
    pub stderr: File,
}

/// 以隐藏方式启动后端，并在它运行第一条指令之前就放进 Job。
pub fn spawn_in_job(
    exe: &Path,
    args: &[OsString],
    cwd: &Path,
    env: &[(&str, Option<&str>)],
    job: &Job,
) -> windows::core::Result<Child> {
    unsafe {
        let (stdout, child_stdout) = output_pipe()?;
        let (stderr, child_stderr) = output_pipe()?;
        let inherit = inheritable();
        let stdin = Owned::new(CreateFileW(
            windows::core::w!("NUL"),
            GENERIC_READ.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            Some(&inherit),
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            None,
        )?);

        // 只让后端继承这三个句柄，其余的一概不传
        let handles = [*stdin, *child_stdout, *child_stderr];
        let jobs = [*job.0];
        let mut list = AttributeList::new(2)?;
        list.set(PROC_THREAD_ATTRIBUTE_HANDLE_LIST as usize, &handles)?;
        list.set(PROC_THREAD_ATTRIBUTE_JOB_LIST as usize, &jobs)?;

        let mut startup = STARTUPINFOEXW::default();
        startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
        startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES | STARTF_USESHOWWINDOW;
        startup.StartupInfo.hStdInput = handles[0];
        startup.StartupInfo.hStdOutput = handles[1];
        startup.StartupInfo.hStdError = handles[2];
        startup.lpAttributeList = list.as_ptr();

        let info = create(
            exe,
            args,
            cwd,
            Some(environment(env)),
            true,
            CREATE_NO_WINDOW | EXTENDED_STARTUPINFO_PRESENT | ABOVE_NORMAL_PRIORITY_CLASS,
            &startup.StartupInfo,
        )?;
        Ok(Child { pid: info.0, process: info.1, stdout, stderr })
    }
}

/// 启动一个和当前进程没有继承关系的程序。尽量脱离当前 Job，这样别人清理自己的进程组时不会带上它。
pub fn spawn_free(exe: &Path, args: &[OsString], cwd: &Path) -> windows::core::Result<(u32, OwnedHandle)> {
    let startup = STARTUPINFOW { cb: size_of::<STARTUPINFOW>() as u32, ..Default::default() };
    match create(exe, args, cwd, None, false, CREATE_BREAKAWAY_FROM_JOB, &startup) {
        // 外层 Job 不允许脱离时退一步，正常启动
        Err(e) if e.code() == ERROR_ACCESS_DENIED.to_hresult() => {
            create(exe, args, cwd, None, false, PROCESS_CREATION_FLAGS(0), &startup)
        }
        result => result,
    }
}

fn create(
    exe: &Path,
    args: &[OsString],
    cwd: &Path,
    env: Option<Vec<u16>>,
    inherit: bool,
    flags: PROCESS_CREATION_FLAGS,
    startup: *const STARTUPINFOW,
) -> windows::core::Result<(u32, OwnedHandle)> {
    let mut line = Vec::new();
    push_arg(&mut line, exe.as_os_str());
    for arg in args {
        line.push(b' ' as u16);
        push_arg(&mut line, arg);
    }
    line.push(0);
    let mut info = PROCESS_INFORMATION::default();
    unsafe {
        CreateProcessW(
            &HSTRING::from(exe.as_os_str()),
            Some(PWSTR(line.as_mut_ptr())),
            None,
            None,
            inherit,
            flags | CREATE_UNICODE_ENVIRONMENT,
            env.as_ref().map(|block| block.as_ptr() as *const c_void),
            &HSTRING::from(cwd.as_os_str()),
            startup,
            &mut info,
        )?;
        drop(Owned::new(info.hThread));
        Ok((info.dwProcessId, OwnedHandle::from_raw_handle(info.hProcess.0)))
    }
}

struct AttributeList {
    // usize 保证对齐
    buffer: Vec<usize>,
}

impl AttributeList {
    unsafe fn new(count: u32) -> windows::core::Result<AttributeList> {
        let mut size = 0usize;
        // 第一次调用只为了拿到所需大小，按约定会返回失败
        let _ = InitializeProcThreadAttributeList(None, count, None, &mut size);
        let mut list = AttributeList { buffer: vec![0; size.div_ceil(size_of::<usize>())] };
        InitializeProcThreadAttributeList(Some(list.as_ptr()), count, None, &mut size)?;
        Ok(list)
    }

    fn as_ptr(&mut self) -> LPPROC_THREAD_ATTRIBUTE_LIST {
        LPPROC_THREAD_ATTRIBUTE_LIST(self.buffer.as_mut_ptr().cast())
    }

    /// `values` 必须活到进程创建完成，系统只保存指针。
    unsafe fn set(&mut self, attribute: usize, values: &[HANDLE]) -> windows::core::Result<()> {
        UpdateProcThreadAttribute(
            self.as_ptr(),
            0,
            attribute,
            Some(values.as_ptr().cast()),
            std::mem::size_of_val(values),
            None,
            None,
        )
    }
}

impl Drop for AttributeList {
    fn drop(&mut self) {
        unsafe { DeleteProcThreadAttributeList(self.as_ptr()) };
    }
}

fn inheritable() -> SECURITY_ATTRIBUTES {
    SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: std::ptr::null_mut(),
        bInheritHandle: true.into(),
    }
}

unsafe fn output_pipe() -> windows::core::Result<(File, Owned<HANDLE>)> {
    let (mut read, mut write) = (HANDLE::default(), HANDLE::default());
    CreatePipe(&mut read, &mut write, Some(&inheritable()), 1 << 16)?;
    let (read, write) = (Owned::new(read), Owned::new(write));
    SetHandleInformation(*read, HANDLE_FLAG_INHERIT.0, HANDLE_FLAGS(0))?;
    let file = File::from_raw_handle(read.0);
    std::mem::forget(read);
    Ok((file, write))
}

/// 按 Windows 命令行约定给参数加引号。
fn push_arg(line: &mut Vec<u16>, arg: &OsStr) {
    const QUOTE: u16 = b'"' as u16;
    const SLASH: u16 = b'\\' as u16;
    let arg: Vec<u16> = arg.encode_wide().collect();
    if !arg.is_empty() && !arg.iter().any(|c| [b' ' as u16, b'\t' as u16, QUOTE].contains(c)) {
        line.extend(arg);
        return;
    }
    line.push(QUOTE);
    let mut slashes = 0;
    for c in arg {
        if c == SLASH {
            slashes += 1;
        } else {
            if c == QUOTE {
                line.extend(std::iter::repeat_n(SLASH, slashes + 1));
            }
            slashes = 0;
        }
        line.push(c);
    }
    line.extend(std::iter::repeat_n(SLASH, slashes));
    line.push(QUOTE);
}

/// 当前环境变量加上改动，按系统要求排好序。
fn environment(changes: &[(&str, Option<&str>)]) -> Vec<u16> {
    let key = |name: &OsStr| name.to_string_lossy().to_uppercase();
    let mut vars: BTreeMap<String, (OsString, OsString)> = std::env::vars_os().map(|(k, v)| (key(&k), (k, v))).collect();
    for (name, value) in changes {
        match value {
            Some(value) => {
                vars.insert(name.to_uppercase(), (name.into(), value.into()));
            }
            None => {
                vars.remove(&name.to_uppercase());
            }
        }
    }
    let mut block = Vec::new();
    for (name, value) in vars.into_values() {
        block.extend(name.encode_wide());
        block.push(b'=' as u16);
        block.extend(value.encode_wide());
        block.push(0);
    }
    block.push(0);
    block
}

pub fn raw(handle: &OwnedHandle) -> HANDLE {
    HANDLE(handle.as_raw_handle())
}

/// 等进程结束；超时返回 `None`。
pub fn wait_exit(process: &OwnedHandle, timeout_ms: u32) -> Option<u32> {
    unsafe {
        if WaitForSingleObject(raw(process), timeout_ms) != WAIT_OBJECT_0 {
            return None;
        }
        let mut code = 0u32;
        let _ = GetExitCodeProcess(raw(process), &mut code);
        Some(code)
    }
}

fn open(pid: u32) -> Option<Owned<HANDLE>> {
    unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok().map(|h| Owned::new(h)) }
}

/// 进程的程序文件名，例如 `node.exe`。
pub fn process_name(pid: u32) -> Option<String> {
    let process = open(pid)?;
    let mut buffer = [0u16; 1024];
    let mut length = buffer.len() as u32;
    unsafe { QueryFullProcessImageNameW(*process, PROCESS_NAME_WIN32, PWSTR(buffer.as_mut_ptr()), &mut length) }.ok()?;
    let path = String::from_utf16_lossy(&buffer[..length as usize]);
    path.rsplit('\\').next().map(str::to_string)
}

/// 进程独占的物理内存，和任务管理器“内存”一列同口径。
pub fn memory(pid: u32) -> u64 {
    let Some(process) = open(pid) else { return 0 };
    let mut info = PROCESS_MEMORY_COUNTERS_EX2::default();
    let size = size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32;
    let pointer = (&mut info as *mut PROCESS_MEMORY_COUNTERS_EX2).cast::<PROCESS_MEMORY_COUNTERS>();
    unsafe {
        if GetProcessMemoryInfo(*process, pointer, size).is_ok() {
            return info.PrivateWorkingSetSize as u64;
        }
        // 老系统没有“独占”这一项，用总工作集代替
        let mut basic = PROCESS_MEMORY_COUNTERS::default();
        let size = size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        match GetProcessMemoryInfo(*process, &mut basic, size) {
            Ok(()) => basic.WorkingSetSize as u64,
            Err(_) => 0,
        }
    }
}

/// 进程累计用掉的 CPU 时间，单位毫秒。
pub fn cpu_ms(pid: u32) -> Option<u64> {
    let process = open(pid)?;
    let mut times = [FILETIME::default(); 4];
    let [created, exited, kernel, user] = &mut times;
    unsafe { GetProcessTimes(*process, created, exited, kernel, user) }.ok()?;
    let ms = |t: FILETIME| ((t.dwHighDateTime as u64) << 32 | t.dwLowDateTime as u64) / 10_000;
    Some(ms(times[2]) + ms(times[3]))
}

pub fn kill(pid: u32) -> bool {
    unsafe {
        match OpenProcess(PROCESS_TERMINATE, false, pid) {
            Ok(process) => TerminateProcess(*Owned::new(process), 1).is_ok(),
            Err(_) => false,
        }
    }
}

/// 本机 IPv4 的 TCP 连接表。
fn tcp_rows(class: TCP_TABLE_CLASS) -> Vec<MIB_TCPROW_OWNER_PID> {
    unsafe {
        let mut size = 0u32;
        GetExtendedTcpTable(None, &mut size, false, AF_INET.0 as u32, class, 0);
        for _ in 0..4 {
            let mut buffer = vec![0u32; size as usize / 4 + 64];
            size = (buffer.len() * 4) as u32;
            if GetExtendedTcpTable(Some(buffer.as_mut_ptr().cast()), &mut size, false, AF_INET.0 as u32, class, 0) != 0 {
                continue;
            }
            let count = buffer[0] as usize;
            return std::slice::from_raw_parts(buffer.as_ptr().add(1) as *const MIB_TCPROW_OWNER_PID, count).to_vec();
        }
        Vec::new()
    }
}

/// 哪个进程在本机监听这个端口。
pub fn port_owner(port: u16) -> Option<u32> {
    tcp_rows(TCP_TABLE_OWNER_PID_LISTENER).iter().find(|row| u16::from_be(row.dwLocalPort as u16) == port).map(|row| row.dwOwningPid)
}

/// 正从本机连着 127.0.0.1 这个端口的进程（作为客户端一方），去重。
/// 网页和后端之间有一条一直开着的 WebSocket，浏览器开着 DSH 页面就能在这里看到它。
pub fn port_clients(port: u16) -> Vec<u32> {
    // 127.0.0.1 按网络字节序存放
    const LOOPBACK: u32 = u32::from_ne_bytes([127, 0, 0, 1]);
    let mut ids: Vec<u32> = tcp_rows(TCP_TABLE_OWNER_PID_CONNECTIONS)
        .iter()
        .filter(|row| row.dwState == MIB_TCP_STATE_ESTAB.0 as u32 && row.dwRemoteAddr == LOOPBACK)
        .filter(|row| u16::from_be(row.dwRemotePort as u16) == port)
        .map(|row| row.dwOwningPid)
        .collect();
    ids.sort_unstable();
    ids.dedup();
    ids
}

/// 让进程把暂时用不着的内存交还给系统；之后真用到时系统会自动换回来，只是第一下稍慢。
pub fn trim(pid: u32) -> bool {
    unsafe {
        match OpenProcess(PROCESS_SET_QUOTA | PROCESS_QUERY_INFORMATION, false, pid) {
            Ok(process) => K32EmptyWorkingSet(*Owned::new(process)).as_bool(),
            Err(_) => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    fn quoted(arg: &str) -> String {
        let mut line = Vec::new();
        push_arg(&mut line, OsStr::new(arg));
        String::from_utf16(&line).unwrap()
    }

    #[test]
    fn quotes_like_the_c_runtime() {
        assert_eq!(quoted("--port"), "--port");
        assert_eq!(quoted("C:\\Program Files\\x"), "\"C:\\Program Files\\x\"");
        assert_eq!(quoted("a\"b c"), "\"a\\\"b c\"");
        assert_eq!(quoted("end \\"), "\"end \\\\\"");
        assert_eq!(quoted(""), "\"\"");
    }

    #[test]
    fn child_runs_inside_the_job_and_dies_with_it() {
        let job = Job::new().unwrap();
        let cmd = std::path::PathBuf::from(std::env::var("ComSpec").unwrap());
        let args: Vec<OsString> = ["/d", "/c", "echo %HARNESS_T%& ping -n 30 127.0.0.1 >nul"].iter().map(Into::into).collect();
        let mut child = spawn_in_job(&cmd, &args, &std::env::temp_dir(), &[("HARNESS_T", Some("你好-ok"))], &job).unwrap();
        let mut first = [0u8; 2];
        child.stdout.read_exact(&mut first).unwrap();
        assert!(job.process_ids().contains(&child.pid));
        assert!(memory(child.pid) > 0);
        assert_eq!(process_name(child.pid).unwrap().to_lowercase(), "cmd.exe");
        drop(job);
        assert!(wait_exit(&child.process, 5000).is_some(), "Job 关闭后子进程应当结束");
    }

    #[test]
    fn finds_the_listener() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        assert_eq!(port_owner(port), Some(std::process::id()));
    }
}
