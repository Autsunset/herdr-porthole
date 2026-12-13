use crate::{
    Result,
    route::{owned, wide},
};
use std::{
    collections::VecDeque,
    io,
    os::windows::io::{AsRawHandle, OwnedHandle},
    ptr::{null, null_mut},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::*,
    Storage::FileSystem::*,
    System::{IO::*, Pipes::*, Threading::*},
};

const REQUEST: usize = 32 * 1024;
const RESPONSE: usize = 512 * 1024;
const IO_MS: u32 = 1500;

#[derive(Clone)]
pub struct Signal(Arc<OwnedHandle>);

impl Signal {
    pub fn new() -> Result<Self> {
        Self::named(null())
    }
    pub fn ready(owner: u32) -> Result<Self> {
        Self::named(wide(format!(r"Local\Porthole.v2.ready.{owner}")).as_ptr())
    }
    pub fn listening(id: &str) -> Result<Self> {
        Self::named(wide(format!(r"Local\Porthole.v2.listening.{id}")).as_ptr())
    }
    fn named(name: *const u16) -> Result<Self> {
        Ok(Self(Arc::new(owned(unsafe {
            CreateEventW(null(), 1, 0, name)
        })?)))
    }
    pub fn preview(id: &str) -> Result<Self> {
        Self::named(wide(format!(r"Local\Porthole.preview.{id}")).as_ptr())
    }
    pub fn handle(&self) -> HANDLE {
        self.0.as_raw_handle()
    }
    #[cfg(test)]
    pub fn duplicate(&self) -> Result<OwnedHandle> {
        Ok(self.0.try_clone()?)
    }
    pub fn set(&self) {
        unsafe {
            SetEvent(self.handle());
        }
    }
    pub fn reset(&self) {
        unsafe {
            ResetEvent(self.handle());
        }
    }
    pub fn signaled(&self) -> bool {
        unsafe { WaitForSingleObject(self.handle(), 0) == WAIT_OBJECT_0 }
    }
}

#[derive(Clone)]
pub struct Mailbox {
    wake: Signal,
    queue: Arc<Mutex<VecDeque<url::Url>>>,
}

impl Mailbox {
    pub fn new() -> Result<Self> {
        Ok(Self {
            wake: Signal::new()?,
            queue: Arc::default(),
        })
    }
    pub fn event(&self) -> HANDLE {
        self.wake.handle()
    }
    pub fn send(&self, page: url::Url) -> Result<()> {
        let mut pending = self.queue.lock().unwrap();
        if pending.len() >= 16 {
            return Err("浏览请求过多，请稍后重试".into());
        }
        pending.push_back(page);
        self.wake.set();
        Ok(())
    }
    pub fn receive(&self) -> Option<url::Url> {
        let mut pending = self.queue.lock().unwrap();
        let page = pending.pop_front();
        if pending.is_empty() {
            self.wake.reset();
        }
        page
    }
}

pub fn endpoint(owner: u32) -> String {
    format!(r"\\.\pipe\Porthole.v2.{owner}")
}

fn verify_peer(pipe: HANDLE, client: bool) -> Result<()> {
    let mut pid = 0;
    unsafe {
        let ok = if client {
            GetNamedPipeClientProcessId(pipe, &mut pid)
        } else {
            GetNamedPipeServerProcessId(pipe, &mut pid)
        };
        if ok == 0 {
            return Err(io::Error::last_os_error().into());
        }
        let handle = owned(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid))?;
        let mut buffer = [0u16; 32768];
        let mut size = buffer.len() as u32;
        if QueryFullProcessImageNameW(handle.as_raw_handle(), 0, buffer.as_mut_ptr(), &mut size)
            == 0
        {
            return Err(io::Error::last_os_error().into());
        }
        if std::path::Path::new(&String::from_utf16(&buffer[..size as usize])?)
            != std::env::current_exe()?
        {
            return Err("Porthole 通信端身份不匹配".into());
        }
    }
    Ok(())
}

struct Pipe {
    file: OwnedHandle,
    wake: Signal,
    op: Box<OVERLAPPED>,
}

impl Pipe {
    fn new(file: OwnedHandle) -> Result<Self> {
        Ok(Self {
            file,
            wake: Signal::new()?,
            op: Box::default(),
        })
    }
    fn prepare(&mut self) {
        self.wake.reset();
        *self.op = OVERLAPPED {
            hEvent: self.wake.handle(),
            ..Default::default()
        };
    }
    fn cancel(&self) {
        unsafe {
            let pipe = self.file.as_raw_handle();
            if CancelIoEx(pipe, &*self.op) != 0 {
                let mut bytes = 0;
                GetOverlappedResult(pipe, &*self.op, &mut bytes, 1);
            }
        }
    }
    fn finish(&self, started: i32) -> io::Result<usize> {
        unsafe {
            if started == 0 && GetLastError() != ERROR_IO_PENDING {
                return Err(io::Error::last_os_error());
            }
            let mut bytes = 0;
            if GetOverlappedResultEx(self.file.as_raw_handle(), &*self.op, &mut bytes, IO_MS, 0)
                == 0
            {
                let error = io::Error::last_os_error();
                self.cancel();
                return Err(error);
            }
            Ok(bytes as usize)
        }
    }
    fn send(&mut self, bytes: &[u8]) -> Result<()> {
        self.prepare();
        let started = unsafe {
            WriteFile(
                self.file.as_raw_handle(),
                bytes.as_ptr(),
                bytes.len() as u32,
                null_mut(),
                &mut *self.op,
            )
        };
        if self.finish(started)? != bytes.len() {
            return Err("管道写入不完整".into());
        }
        Ok(())
    }
    fn read(&mut self, limit: usize) -> Result<Vec<u8>> {
        self.prepare();
        let mut data = vec![0; limit];
        let started = unsafe {
            ReadFile(
                self.file.as_raw_handle(),
                data.as_mut_ptr(),
                limit as u32,
                null_mut(),
                &mut *self.op,
            )
        };
        data.truncate(self.finish(started)?);
        Ok(data)
    }
}

pub fn exchange(name: &str, data: &[u8]) -> Result<Option<Vec<u8>>> {
    if data.len() > REQUEST {
        return Err("请求过长".into());
    }
    let path = wide(name);
    let deadline = Instant::now() + Duration::from_millis(IO_MS.into());
    let file = loop {
        let file = unsafe {
            CreateFileW(
                path.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                0,
                null(),
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION,
                null_mut(),
            )
        };
        if file != INVALID_HANDLE_VALUE {
            break owned(file)?;
        }
        let error = io::Error::last_os_error();
        match error.raw_os_error().map(|code| code as u32) {
            Some(ERROR_FILE_NOT_FOUND) => return Ok(None),
            Some(ERROR_PIPE_BUSY) if Instant::now() < deadline => {
                if unsafe { WaitNamedPipeW(path.as_ptr(), IO_MS) } == 0 {
                    return Err(io::Error::last_os_error().into());
                }
            }
            _ => return Err(error.into()),
        }
    };
    verify_peer(file.as_raw_handle(), false)?;
    let mut pipe = Pipe::new(file)?;
    pipe.send(data)?;
    Ok(Some(pipe.read(RESPONSE)?))
}

pub struct Inbox(Pipe);

impl Inbox {
    pub fn create(name: &str) -> Result<Self> {
        let handle = owned(unsafe {
            CreateNamedPipeW(
                wide(name).as_ptr(),
                PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE | FILE_FLAG_OVERLAPPED,
                PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE | PIPE_REJECT_REMOTE_CLIENTS,
                1,
                RESPONSE as u32,
                REQUEST as u32,
                IO_MS,
                null(),
            )
        })?;
        let mut server = Self(Pipe::new(handle)?);
        server.listen()?;
        Ok(server)
    }
    pub fn event(&self) -> HANDLE {
        self.0.wake.handle()
    }
    fn listen(&mut self) -> Result<()> {
        self.0.prepare();
        unsafe {
            if ConnectNamedPipe(self.0.file.as_raw_handle(), &mut *self.0.op) == 0 {
                match GetLastError() {
                    ERROR_IO_PENDING => return Ok(()),
                    ERROR_PIPE_CONNECTED => (),
                    _ => return Err(io::Error::last_os_error().into()),
                }
            }
        }
        self.0.wake.set();
        Ok(())
    }
    pub fn serve(&mut self, handle: impl FnOnce(&[u8]) -> Vec<u8>) -> Result<()> {
        let pipe = self.0.file.as_raw_handle();
        if verify_peer(pipe, true).is_ok()
            && let Ok(request) = self.0.read(REQUEST)
        {
            let reply = handle(&request);
            if reply.len() <= RESPONSE && self.0.send(&reply).is_ok() {
                let _ = self.0.read(1);
            }
        }
        unsafe {
            DisconnectNamedPipe(pipe);
        }
        self.listen()
    }
}

impl Drop for Inbox {
    fn drop(&mut self) {
        self.0.cancel();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn repeated_request_reply() -> Result<()> {
        let key = endpoint(std::process::id());
        let mut server = Inbox::create(&key)?;
        assert!(Inbox::create(&key).is_err());
        for raw in ["http://localhost:3000/", "https://[::1]:8080/docs?a=1#b"] {
            let key = key.clone();
            let client = std::thread::spawn(move || {
                exchange(&key, raw.as_bytes()).map_err(|e| e.to_string())
            });
            assert_eq!(
                unsafe { WaitForSingleObject(server.event(), 3000) },
                WAIT_OBJECT_0
            );
            server.serve(|req| req.to_vec())?;
            assert_eq!(client.join().unwrap()?.unwrap(), raw.as_bytes());
        }
        drop(server);
        assert!(exchange(&key, b"list")?.is_none());
        Ok(())
    }

    #[test]
    fn mailbox_wakes_without_polling() -> Result<()> {
        let mailbox = Mailbox::new()?;
        let page = url::Url::parse("https://localhost/")?;
        for _ in 0..16 {
            mailbox.send(page.clone())?;
        }
        assert!(mailbox.send(page).is_err());
        for _ in 0..16 {
            assert!(mailbox.wake.signaled());
            assert!(mailbox.receive().is_some());
        }
        assert!(!mailbox.wake.signaled());
        Ok(())
    }
}
