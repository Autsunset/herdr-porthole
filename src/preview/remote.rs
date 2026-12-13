use crate::{Result, inbox::Signal};
use percent_encoding::percent_decode_str;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    io::Read,
    os::windows::{io::AsRawHandle, process::CommandExt},
    path::PathBuf,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{Foundation::*, System::Threading::*};

pub const MAX: usize = 16 * 1024 * 1024;
pub const TEXT_LIMIT: usize = 1024 * 1024;
const BLOCK: usize = 4 * 1024 * 1024;
const READER: &str = include_str!("remote.sh");

#[derive(Serialize, Deserialize)]
pub struct Source {
    pub machine: String,
    pub identity: String,
    cwd: String,
    path: String,
    alternate: String,
    pub extension: String,
}

pub struct Transfer {
    pub stamp: String,
    pub size: u64,
    first: Option<Vec<u8>>,
}

#[cfg(test)]
pub fn fixture(job: &Job, target: &str, pid: u32, descriptor: u32) -> Result<Option<Source>> {
    let data: serde_json::Value =
        serde_json::from_slice(&job.hc(&["machine", "ls", "--json"], 1024 * 1024)?)?;
    let Some(entry) = data["machines"].as_array().and_then(|entries| {
        entries.iter().find(|entry| {
            entry["target"] == target && entry["via"] == false && entry["temporary"] != true
        })
    }) else {
        return Ok(None);
    };
    let cwd = format!("/proc/{pid}/fd");
    let mut source = Source::new(
        job,
        entry["name"].as_str().ok_or("缺少机器名")?,
        &cwd,
        "./test.png",
    )?;
    source.path = format!("./{descriptor}");
    Ok(Some(source))
}

pub fn core() -> PathBuf {
    let folder = PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default())
        .join("Programs/herdr-core");
    for name in ["hc.exe", "herdr-core.exe"] {
        let path = folder.join(name);
        if path.is_file() {
            return path;
        }
    }
    "hc.exe".into()
}

pub struct Job {
    cancel: Signal,
    deadline: Instant,
}

impl Job {
    pub fn new(id: &str) -> Result<Self> {
        Ok(Self {
            cancel: Signal::preview(id)?,
            deadline: Instant::now() + Duration::from_secs(24),
        })
    }
    pub fn check(&self) -> Result<()> {
        if self.cancel.signaled() {
            return Err("已取消预览".into());
        }
        if self.deadline <= Instant::now() {
            return Err("预览超时".into());
        }
        Ok(())
    }
    fn hc(&self, args: &[&str], limit: usize) -> Result<Vec<u8>> {
        self.check()?;
        let mut child = Command::new(core())
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()?;
        fn drain(stream: impl Read, limit: usize) -> std::io::Result<Vec<u8>> {
            let mut output = Vec::new();
            stream.take(limit as u64 + 1).read_to_end(&mut output)?;
            Ok(output)
        }
        let stdout = child.stdout.take().ok_or("缺少输出管道")?;
        let stderr = child.stderr.take().ok_or("缺少错误管道")?;
        let out = thread::spawn(move || drain(stdout, limit));
        let err = thread::spawn(move || drain(stderr, 65536));
        let handles = [self.cancel.handle(), child.as_raw_handle()];
        let remaining = self
            .deadline
            .saturating_duration_since(Instant::now())
            .as_millis() as u32;
        let reason = unsafe { WaitForMultipleObjects(2, handles.as_ptr(), 0, remaining) };
        if reason != WAIT_OBJECT_0 + 1 {
            let _ = child.kill();
        }
        let status = child.wait()?;
        let output = out.join().map_err(|_| "读取失败")??;
        let errors = err.join().map_err(|_| "读取错误日志失败")??;
        self.check()?;
        if !status.success() || reason != WAIT_OBJECT_0 + 1 {
            return Err(format!(
                "Herdr Core：{}",
                String::from_utf8_lossy(&errors[..errors.len().min(768)])
            )
            .into());
        }
        if output.len() > limit {
            return Err("Herdr Core 输出超出上限".into());
        }
        Ok(output)
    }
    fn machine(&self, name: &str) -> Result<serde_json::Value> {
        if name.is_empty() || name.starts_with('-') || name.len() > 256 {
            return Err("无效的机器名".into());
        }
        let data: serde_json::Value =
            serde_json::from_slice(&self.hc(&["machine", "ls", "--json"], 1024 * 1024)?)?;
        let mut entries = data["machines"]
            .as_array()
            .ok_or("无法读取机器列表")?
            .iter()
            .filter(|entry| entry["name"] == name && entry["temporary"] != true);
        let machine = entries.next().ok_or("未登记的远程主机")?;
        if entries.next().is_some() {
            return Err("存在重名机器".into());
        }
        Ok(machine.clone())
    }
}

fn strip_location(path: &str) -> &str {
    let number = |value: &str| !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit());
    if let Some((name, location)) = path.rsplit_once("#L")
        && location.split_once('-').map_or_else(
            || number(location),
            |(start, end)| number(start) && number(end.trim_start_matches('L')),
        )
    {
        return name;
    }
    if let Some((name, last)) = path.rsplit_once(':') {
        if number(last) {
            if let Some((base, line)) = name.rsplit_once(':')
                && number(line)
            {
                return base;
            }
            return name;
        }
        if let Some((start, end)) = last.split_once('-')
            && number(start)
            && number(end)
        {
            return name;
        }
    }
    path
}

fn path_from_uri(raw: &str, entry: &serde_json::Value) -> Result<String> {
    let uri = url::Url::parse(raw)?;
    if uri.scheme() != "file"
        || uri.query().is_some()
        || uri.port().is_some()
        || !uri.username().is_empty()
        || uri.password().is_some()
        || raw.contains('\\')
    {
        return Err("无效的文件 URI".into());
    }
    if let Some(anchor) = uri.fragment() {
        let part = anchor.strip_prefix('L').ok_or("无效的位置")?;
        let mut coords = part.split('C');
        if coords
            .by_ref()
            .take(2)
            .any(|value| value.parse::<u32>().is_err())
            || coords.next().is_some()
        {
            return Err("无效的位置".into());
        }
    }
    if let Some(host) = uri.host_str()
        && !host.eq_ignore_ascii_case("localhost")
        && !["name", "target", "host"].iter().any(|key| {
            entry[key]
                .as_str()
                .is_some_and(|name| name.eq_ignore_ascii_case(host))
        })
    {
        return Err("文件 URI 与来源机器不匹配".into());
    }
    let path = percent_decode_str(uri.path()).decode_utf8()?;
    if !path.starts_with('/') || path.contains('\0') {
        return Err("无效的文件路径".into());
    }
    Ok(path.into_owned())
}

impl Source {
    pub fn new(job: &Job, machine: &str, cwd: &str, raw: &str) -> Result<Self> {
        if cwd.len() > 4096 || raw.is_empty() || raw.len() > 4096 || raw.contains('\0') {
            return Err("无效的文件路径".into());
        }
        let entry = job.machine(machine)?;
        let identity = entry["id"]
            .as_str()
            .filter(|id| !id.is_empty())
            .ok_or("缺少远程机器 ID")?
            .to_owned();
        let uri = raw
            .get(..5)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("file:"));
        let path = if uri {
            path_from_uri(raw, &entry)?
        } else {
            raw.to_owned()
        };
        let stripped = if uri { &path } else { strip_location(&path) };
        let alternate = if stripped == path {
            String::new()
        } else {
            stripped.to_owned()
        };
        let extension = stripped
            .rsplit_once('.')
            .ok_or("不支持的文件")?
            .1
            .to_ascii_lowercase();
        if !matches!(
            extension.as_str(),
            "jpg"
                | "jpeg"
                | "gif"
                | "png"
                | "webp"
                | "svg"
                | "pdf"
                | "txt"
                | "md"
                | "markdown"
                | "json"
                | "yml"
                | "yaml"
                | "log"
        ) {
            return Err("不支持的文件格式".into());
        }
        Ok(Self {
            machine: machine.to_owned(),
            identity,
            cwd: cwd.to_owned(),
            path,
            alternate,
            extension,
        })
    }
    pub fn text(&self) -> bool {
        matches!(
            self.extension.as_str(),
            "txt" | "md" | "markdown" | "json" | "yml" | "yaml" | "log"
        )
    }
    fn call(&self, job: &Job, mode: &str, offset: usize, block: usize) -> Result<Vec<u8>> {
        let script = READER.replace("\r\n", "\n");
        job.hc(
            &[
                "exec",
                "--on",
                &self.machine,
                "--timeout",
                "20",
                "sh",
                "-c",
                &script,
                "porthole",
                &self.cwd,
                &self.path,
                &self.alternate,
                mode,
                &block
                    .saturating_mul(if self.text() { 1 } else { 4 })
                    .to_string(),
                &block.to_string(),
                &offset.to_string(),
            ],
            block + 1024,
        )
    }
    pub fn begin(&self, job: &Job, prefetch: bool) -> Result<Transfer> {
        let entry = job.machine(&self.machine)?;
        if entry["id"] != self.identity {
            return Err("来源机器已变更，请重新点击文件".into());
        }
        let response = if prefetch {
            self.fetch(job, 0)?
        } else {
            self.call(job, "stat", 0, 1024)?
        };
        let end = response
            .iter()
            .position(|byte| *byte == b'\n')
            .filter(|end| *end <= 512)
            .ok_or("无效的文件状态")?;
        let stamp = std::str::from_utf8(&response[..end])?;
        let size = stamp
            .split_once('|')
            .ok_or("无法获取文件状态")?
            .0
            .parse::<u64>()?;
        if !self.text() && (size == 0 || size > MAX as u64) {
            return Err("文件为空或超过 16 MiB".into());
        }
        Ok(Transfer {
            stamp: stamp.to_owned(),
            size,
            first: prefetch.then_some(response),
        })
    }
    fn fetch(&self, job: &Job, offset: usize) -> Result<Vec<u8>> {
        if self.text() {
            self.call(job, "read", offset, TEXT_LIMIT)
        } else {
            self.call(job, "binary", offset, BLOCK)
        }
    }
    pub fn read(&self, job: &Job, transfer: &mut Transfer) -> Result<Vec<u8>> {
        let block = if self.text() { TEXT_LIMIT } else { BLOCK };
        let size = transfer
            .size
            .min(if self.text() { TEXT_LIMIT } else { MAX } as u64) as usize;
        let mut data = Vec::with_capacity(size);
        let mut checksum = String::new();
        for offset in 0..size.div_ceil(block).max(1) {
            let chunk = match transfer.first.take() {
                Some(first) => first,
                None => self.fetch(job, offset)?,
            };
            let mut frame = chunk
                .strip_prefix(transfer.stamp.as_bytes())
                .and_then(|rest| rest.strip_prefix(b"\n"))
                .ok_or("远程文件已更改，请刷新")?;
            if offset == 0 {
                let (hash, rest) = frame.split_at_checked(64).ok_or("缺少内容校验")?;
                checksum = std::str::from_utf8(hash)?.to_string();
                frame = rest.strip_prefix(b"\n").ok_or("校验头无效")?;
            }
            if frame.len() != block.min(size - data.len()) {
                return Err("文件传输不完整".into());
            }
            data.extend_from_slice(frame);
        }
        if format!("{:x}", Sha256::digest(&data)) != checksum {
            return Err("远程文件摘要不匹配".into());
        }
        Ok(data)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn literal_names_and_coordinates() {
        for raw in ["./a.png:17", "./a.png:1:2", "./a.png#L4-L8", "./a.png:3-9"] {
            assert_eq!(strip_location(raw), "./a.png");
        }
        assert_eq!(strip_location("/a:1/b.txt"), "/a:1/b.txt");
    }
    #[test]
    fn validates_file_authority() -> Result<()> {
        let entry = serde_json::json!({"name":"dev"});
        assert_eq!(
            path_from_uri("file://dev/a%20b.png#L3C4", &entry)?,
            "/a b.png"
        );
        for raw in [
            "file://other/a.png",
            "file:///a%00b.png",
            "file:///a.png?data",
            "file://user@dev/a.png",
        ] {
            assert!(path_from_uri(raw, &entry).is_err());
        }
        Ok(())
    }
}
