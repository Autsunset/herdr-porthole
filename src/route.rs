use crate::{Result, input};
use std::{
    ffi::OsStr,
    io,
    mem::{size_of, zeroed},
    net::{IpAddr, Ipv4Addr, Ipv6Addr, TcpListener},
    os::windows::{
        ffi::OsStrExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::PathBuf,
    ptr::null,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::*,
    NetworkManagement::IpHelper::*,
    Networking::WinSock::{AF_INET, AF_INET6},
    System::{
        Diagnostics::ToolHelp::*, JobObjects::*, SystemInformation::GetSystemDirectoryW,
        Threading::*,
    },
};

pub fn wide(text: impl AsRef<OsStr>) -> Vec<u16> {
    text.as_ref().encode_wide().chain([0]).collect()
}

pub(crate) fn owned(handle: HANDLE) -> Result<OwnedHandle> {
    if handle.is_null() || handle == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error().into());
    }
    Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
}

pub fn herdr_parent() -> Result<u32> {
    unsafe {
        let snapshot = owned(CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0))?;
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..zeroed()
        };
        let mut next = Process32FirstW(snapshot.as_raw_handle(), &mut entry);
        while next != 0 {
            if entry.th32ProcessID == std::process::id() {
                herdr_handle(entry.th32ParentProcessID)?;
                return Ok(entry.th32ParentProcessID);
            }
            next = Process32NextW(snapshot.as_raw_handle(), &mut entry);
        }
    }
    Err("找不到启动 Porthole 的 Herdr".into())
}

pub fn herdr_handle(pid: u32) -> Result<OwnedHandle> {
    unsafe {
        let process = owned(OpenProcess(
            PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION,
            0,
            pid,
        ))?;
        let mut path = [0u16; 32768];
        let mut len = path.len() as u32;
        if QueryFullProcessImageNameW(process.as_raw_handle(), 0, path.as_mut_ptr(), &mut len) == 0
            || !String::from_utf16_lossy(&path[..len as usize])
                .to_ascii_lowercase()
                .ends_with("\\herdr-app.exe")
        {
            return Err("启动进程不是 Herdr App".into());
        }
        Ok(process)
    }
}

fn listener_owner(port: u16, bind: IpAddr) -> Result<Option<u32>> {
    let mut table = vec![0u32; 1024];
    for _ in 0..4 {
        let mut bytes = size_of_val(table.as_slice()) as u32;
        let result = unsafe {
            GetExtendedTcpTable(
                table.as_mut_ptr().cast(),
                &mut bytes,
                0,
                if bind.is_ipv4() { AF_INET } else { AF_INET6 } as u32,
                TCP_TABLE_OWNER_PID_LISTENER,
                0,
            )
        };
        if result == ERROR_INSUFFICIENT_BUFFER && bytes <= 4 * 1024 * 1024 {
            table.resize((bytes as usize).div_ceil(4), 0);
            continue;
        }
        if result != NO_ERROR {
            return Err(io::Error::from_raw_os_error(result as i32).into());
        }
        let mut owner = None;
        let stride = if bind.is_ipv4() {
            size_of::<MIB_TCPROW_OWNER_PID>()
        } else {
            size_of::<MIB_TCP6ROW_OWNER_PID>()
        } / 4;
        for record in table[1..].chunks_exact(stride).take(table[0] as usize) {
            let (address, local_port, pid) = unsafe {
                if bind.is_ipv4() {
                    let row = &*record.as_ptr().cast::<MIB_TCPROW_OWNER_PID>();
                    (
                        IpAddr::from(row.dwLocalAddr.to_ne_bytes()),
                        row.dwLocalPort,
                        row.dwOwningPid,
                    )
                } else {
                    let row = &*record.as_ptr().cast::<MIB_TCP6ROW_OWNER_PID>();
                    (
                        IpAddr::from(row.ucLocalAddr),
                        row.dwLocalPort,
                        row.dwOwningPid,
                    )
                }
            };
            if u16::from_be(local_port as u16) != port {
                continue;
            }
            if address.is_unspecified() || address == bind && owner.is_some() {
                return Err("本地转发端口归属不明确".into());
            }
            if address == bind {
                owner = Some(pid);
            }
        }
        return Ok(owner);
    }
    Err("无法确认监听端口".into())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Browser,
    Local(&'static str, u16),
}

const V4: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);
const V6: IpAddr = IpAddr::V6(Ipv6Addr::LOCALHOST);

impl Kind {
    pub fn local(page: &url::Url) -> Result<Self> {
        let host = match page.host_str() {
            Some("127.0.0.1") => "127.0.0.1",
            Some("localhost") => "localhost",
            Some("[::1]") => "[::1]",
            _ => return Err("外部浏览器只支持远程回环地址".into()),
        };
        Ok(Self::Local(
            host,
            page.port_or_known_default().ok_or("无效端口")?,
        ))
    }

    fn bindings(self) -> &'static [IpAddr] {
        match self {
            Self::Local("localhost", _) => &[V4, V6],
            Self::Local("[::1]", _) => &[V6],
            _ => &[V4],
        }
    }

    fn candidate(self, preferred: bool) -> io::Result<u16> {
        let mut port = match self {
            Self::Local(_, port) if preferred => port,
            _ => 0,
        };
        let mut probes = Vec::new();
        for &address in self.bindings() {
            let listener = TcpListener::bind((address, port))?;
            port = listener.local_addr()?.port();
            probes.push(listener);
        }
        Ok(port)
    }

    fn arguments(self, port: u16) -> String {
        match self {
            Self::Browser => format!("-D 127.0.0.1:{port}"),
            Self::Local(host, remote) => self
                .bindings()
                .iter()
                .map(|bind| {
                    let address = if bind.is_ipv6() { "[::1]" } else { "127.0.0.1" };
                    format!("-L {address}:{port}:{host}:{remote}")
                })
                .collect::<Vec<_>>()
                .join(" "),
        }
    }
}

pub struct Route {
    _job: OwnedHandle,
    pub process: OwnedHandle,
    pub port: u16,
    pid: u32,
}

impl Route {
    fn start(port: u16, arguments: &str) -> Result<Self> {
        unsafe {
            let mut directory = [0u16; 1024];
            let length =
                GetSystemDirectoryW(directory.as_mut_ptr(), directory.len() as u32) as usize;
            if length == 0 || length >= directory.len() {
                return Err("无法定位 Windows 系统目录".into());
            }
            let ssh =
                PathBuf::from(String::from_utf16(&directory[..length])?).join("OpenSSH\\ssh.exe");
            let job = owned(CreateJobObjectW(null(), null()))?;
            let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = zeroed();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            if SetInformationJobObject(
                job.as_raw_handle(),
                JobObjectExtendedLimitInformation,
                (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                size_of_val(&limits) as u32,
            ) == 0
            {
                return Err(io::Error::last_os_error().into());
            }
            let startup = STARTUPINFOW {
                cb: size_of::<STARTUPINFOW>() as u32,
                ..zeroed()
            };
            let mut child: PROCESS_INFORMATION = zeroed();
            let mut command = wide(format!("ssh.exe {arguments}"));
            if CreateProcessW(
                wide(ssh).as_ptr(),
                command.as_mut_ptr(),
                null(),
                null(),
                0,
                DETACHED_PROCESS | CREATE_SUSPENDED,
                null(),
                null(),
                &startup,
                &mut child,
            ) == 0
            {
                return Err(io::Error::last_os_error().into());
            }
            let process = owned(child.hProcess)?;
            let thread = owned(child.hThread)?;
            if AssignProcessToJobObject(job.as_raw_handle(), process.as_raw_handle()) == 0 {
                let error = io::Error::last_os_error();
                TerminateProcess(process.as_raw_handle(), 1);
                return Err(error.into());
            }
            if ResumeThread(thread.as_raw_handle()) == u32::MAX {
                return Err(io::Error::last_os_error().into());
            }
            Ok(Self {
                _job: job,
                process,
                port,
                pid: child.dwProcessId,
            })
        }
    }

    #[cfg(test)]
    pub fn connect(raw: &str, kind: Kind) -> Result<Self> {
        Self::connect_until(raw, kind, &crate::inbox::Signal::new()?)
    }

    pub fn connect_until(raw: &str, kind: Kind, cancel: &crate::inbox::Signal) -> Result<Self> {
        let destination = input::destination(raw)?;
        let deadline = Instant::now() + Duration::from_secs(15);
        for attempt in 0..3 {
            if cancel.signaled() {
                return Err("已取消".into());
            }
            let port = match kind.candidate(attempt == 0) {
                Ok(port) => port,
                Err(_) if attempt == 0 => continue,
                Err(error) => return Err(error.into()),
            };
            let forwarding = kind.arguments(port);
            let arguments = format!(
                "-N -T -S none {forwarding} -o BatchMode=yes -o StrictHostKeyChecking=yes \
                 -o ExitOnForwardFailure=yes -o ConnectTimeout=8 -o ConnectionAttempts=1 \
                 -o ServerAliveInterval=15 -o ServerAliveCountMax=3 -o ForkAfterAuthentication=no \
                 -o PermitLocalCommand=no -o RemoteCommand=none -o ControlMaster=no {destination}"
            );
            let route = Self::start(port, &arguments)?;
            let wait = [cancel.handle(), route.process.as_raw_handle()];
            let mut delay = 20;
            while Instant::now() < deadline {
                let status =
                    unsafe { WaitForMultipleObjects(wait.len() as u32, wait.as_ptr(), 0, delay) };
                if status == WAIT_OBJECT_0 {
                    return Err("已取消".into());
                }
                let mut ready = true;
                let mut conflict = false;
                for &address in kind.bindings() {
                    let owner = listener_owner(port, address)?;
                    ready &= owner == Some(route.pid);
                    conflict |= owner.is_some_and(|pid| pid != route.pid);
                }
                if conflict {
                    break;
                }
                if status != WAIT_TIMEOUT {
                    return Err("SSH 启动失败，请检查主机指纹、密钥、别名及转发权限".into());
                }
                if ready {
                    return Ok(route);
                }
                delay = (delay * 2).min(500);
            }
            if Instant::now() >= deadline {
                break;
            }
        }
        Err("SSH 路由启动超时或端口冲突".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verifies_listener_pid() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        assert_eq!(listener_owner(port, V4).unwrap(), Some(std::process::id()));
        let listener = TcpListener::bind((V6, 0)).unwrap();
        assert_eq!(
            listener_owner(listener.local_addr().unwrap().port(), V6).unwrap(),
            Some(std::process::id())
        );
    }

    #[test]
    fn loopback_forward_handles_collisions() {
        let busy = TcpListener::bind((V4, 0)).unwrap();
        let port = busy.local_addr().unwrap().port();
        let kind = Kind::Local("localhost", port);
        assert!(kind.candidate(true).is_err());
        assert_ne!(kind.candidate(false).unwrap(), port);
        assert_eq!(
            kind.arguments(4567),
            format!("-L 127.0.0.1:4567:localhost:{port} -L [::1]:4567:localhost:{port}")
        );
        assert!(Kind::local(&input::page("https://example.test").unwrap()).is_err());
    }

    #[test]
    #[ignore = "requires Windows OpenSSH"]
    fn job_releases_ssh() -> Result<()> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let port = listener.local_addr()?.port();
        let route = Route::start(
            0,
            &format!("-F none -o BatchMode=yes -o ConnectTimeout=10 -p {port} -- 127.0.0.1"),
        )?;
        let process = route.process.try_clone()?;
        assert_eq!(
            unsafe { WaitForSingleObject(process.as_raw_handle(), 250) },
            WAIT_TIMEOUT
        );
        drop(route);
        assert_eq!(
            unsafe { WaitForSingleObject(process.as_raw_handle(), 3000) },
            WAIT_OBJECT_0
        );
        Ok(())
    }
}
