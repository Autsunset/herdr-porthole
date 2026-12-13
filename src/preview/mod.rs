mod decode;
mod remote;

use crate::{Result, inbox::Signal};
use remote::{Job, Source};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{Read, Write},
    os::windows::fs::MetadataExt,
    path::PathBuf,
    time::{Duration, SystemTime},
};

const CAPACITY: u64 = 256 * 1024 * 1024;
const RETENTION: Duration = Duration::from_secs(7 * 86400);
const PREFIX: &str = "cache/porthole/v2/";

fn token(value: &str) -> Result<&str> {
    if value.len() != 32 || !value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err("无效的预览任务".into());
    }
    Ok(value)
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

#[derive(Serialize, Deserialize)]
struct Entry {
    stamp: String,
    metadata: Value,
}

struct Cache(PathBuf);

impl Cache {
    fn open() -> Result<Self> {
        let executable = std::env::current_exe()?;
        let home = executable.ancestors().nth(3).ok_or("无效的 Mod 目录")?;
        if !executable
            .parent()
            .is_some_and(|folder| folder.ends_with("mods/porthole"))
        {
            return Err("预览请从 Herdr 中的 Porthole 打开".into());
        }
        let mut current = home.canonicalize()?;
        for name in ["cache", "porthole", "v2"] {
            let path = current.join(name);
            fs::create_dir_all(&path)?;
            if path.symlink_metadata()?.file_attributes() & 0x400 != 0
                || path.canonicalize()?.parent() != Some(&current)
            {
                return Err("不使用链接缓存目录".into());
            }
            current = path;
        }
        Ok(Self(current))
    }
    fn lock(&self) -> Result<File> {
        let file = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(self.0.join(".lock"))?;
        file.lock()?;
        Ok(file)
    }
    fn validate_name(name: &str) -> Result<()> {
        let (key, extension) = name.split_once('.').ok_or("缓存名无效")?;
        if !matches!(key.len(), 32 | 64)
            || !key.bytes().all(|byte| byte.is_ascii_hexdigit())
            || !matches!(
                extension,
                "png" | "jpg" | "gif" | "webp" | "svg" | "txt" | "req" | "json" | "pdf" | "partial"
            )
        {
            return Err("缓存路径无效".into());
        }
        Ok(())
    }
    fn path(&self, name: &str) -> Result<PathBuf> {
        Self::validate_name(name)?;
        let path = self.0.join(name);
        if let Ok(meta) = path.symlink_metadata()
            && (!meta.is_file() || meta.file_attributes() & 0x400 != 0)
        {
            return Err("缓存项不是普通文件".into());
        }
        Ok(path)
    }
    fn put(&self, name: &str, bytes: &[u8]) -> Result<()> {
        let path = self.path(name)?;
        let temp = self.path(&format!("{:032x}.partial", std::process::id()))?;
        if temp.try_exists()? {
            fs::remove_file(&temp)?;
        }
        let mut file = File::create_new(&temp)?;
        file.write_all(bytes)?;
        drop(file);
        fs::rename(temp, path)?;
        Ok(())
    }
    fn read(&self, name: &str, cap: usize) -> Result<Vec<u8>> {
        let path = self.path(name)?;
        let file = File::open(path)?;
        let mut data = Vec::new();
        file.take(cap as u64 + 1).read_to_end(&mut data)?;
        if data.len() > cap {
            return Err("缓存内容超限".into());
        }
        Ok(data)
    }
    fn touch(&self, name: &str) -> Result<()> {
        File::options()
            .write(true)
            .open(self.path(name)?)?
            .set_modified(SystemTime::now())?;
        Ok(())
    }
    fn trim(&self, capacity: u64, protected: &[&str]) -> Result<usize> {
        let mut entries = Vec::new();
        let mut total = 0;
        for entry in fs::read_dir(&self.0)? {
            let entry = entry?;
            let Some(name) = entry.file_name().to_str().map(String::from) else {
                continue;
            };
            if Self::validate_name(&name).is_err() {
                continue;
            }
            let metadata = entry.metadata()?;
            if !metadata.is_file() || metadata.file_attributes() & 0x400 != 0 {
                continue;
            }
            total += metadata.len();
            if !protected.contains(&name.as_str()) {
                entries.push((metadata.modified()?, metadata.len(), entry.path()));
            }
        }
        entries.sort_unstable_by_key(|item| item.0);
        let mut deleted = 0;
        for (time, size, path) in entries {
            if time.elapsed().unwrap_or_default() < RETENTION && total <= capacity {
                break;
            }
            if fs::remove_file(path).is_ok() {
                total -= size;
                deleted += 1;
            }
        }
        if total > capacity {
            return Err("预览缓存已满，关闭旧预览后重试".into());
        }
        Ok(deleted)
    }
    fn lookup(&self, index: &str, stamp: &str) -> Option<Value> {
        let entry: Entry = serde_json::from_slice(&self.read(index, 8192).ok()?).ok()?;
        if entry.stamp != stamp {
            return None;
        }
        let asset = entry.metadata["asset"].as_str()?.strip_prefix(PREFIX)?;
        self.touch(asset).ok()?;
        self.touch(index).ok()?;
        let mut value = entry.metadata;
        value["cached"] = Value::Bool(true);
        Some(value)
    }
    fn load(&self, job: &Job, ticket: &str, number: u32) -> Result<Value> {
        let request = format!("{}.req", token(ticket)?);
        let source_bytes = self
            .read(&request, 96 * 1024)
            .map_err(|_| "预览记录已过期，请重新点击文件")?;
        let source: Source = serde_json::from_slice(&source_bytes)?;
        if number == 0 || (number != 1 && source.extension != "pdf") {
            return Err("无效页码".into());
        }
        let key = digest(&source_bytes);
        let index = format!("{}.json", digest(format!("{key}:{number}").as_bytes()));
        let pdf = source.extension == "pdf";
        let cold = !pdf && !self.path(&index)?.try_exists()?;
        let mut transfer = source.begin(job, cold)?;
        let raw = format!(
            "{}.pdf",
            digest(format!("{key}:{}", transfer.stamp).as_bytes())
        );
        let cached = {
            let _lock = self.lock()?;
            self.touch(&request)?;
            if let Some(hit) = self.lookup(&index, &transfer.stamp) {
                return Ok(hit);
            }
            if pdf {
                self.read(&raw, remote::MAX).ok()
            } else {
                None
            }
        };
        let download = cached.is_none();
        let bytes = match cached {
            Some(bytes) => bytes,
            None => source.read(job, &mut transfer)?,
        };
        let remote::Transfer { stamp, size, .. } = transfer;
        job.check()?;
        if pdf && download {
            let _lock = self.lock()?;
            self.put(&raw, &bytes)?;
            self.trim(CAPACITY, &[&request, &raw])?;
        }
        let media = decode::decode(
            bytes,
            &source.extension,
            number,
            source.text() && size > remote::TEXT_LIMIT as u64,
        )?;
        job.check()?;
        let name = format!("{}.{}", digest(&media.bytes), media.format);
        let metadata = json!({"asset":format!("{PREFIX}{name}"),"width":media.width,"height":media.height,
            "kind":if media.format=="txt" {"text"}else{"image"},"size":size,"page":number,"pages":media.pages,
            "notice":media.notice,"cached":!download});
        let _lock = self.lock()?;
        if self.touch(&name).is_err() {
            self.put(&name, &media.bytes)?;
        }
        self.put(
            &index,
            &serde_json::to_vec(&Entry {
                stamp,
                metadata: metadata.clone(),
            })?,
        )?;
        self.trim(CAPACITY, &[&request, &index, &name])?;
        Ok(metadata)
    }
}

pub fn run(args: &[String]) -> Result<Value> {
    match args {
        [action] if action == "check" => Ok(json!({"core":remote::core(),"engine":"Rust"})),
        [action, id] if action == "cancel" => {
            Signal::preview(token(id)?)?.set();
            Ok(json!({"cancelled":true}))
        }
        [action] if action == "clean" => {
            let cache = Cache::open()?;
            let _lock = cache.lock()?;
            Ok(json!({"removed":cache.trim(CAPACITY,&[])?}))
        }
        [action, ticket, machine, cwd, raw] if action == "prepare" => {
            let cache = Cache::open()?;
            let job = Job::new(token(ticket)?)?;
            let source = Source::new(&job, machine, cwd, raw)?;
            let _lock = cache.lock()?;
            let request = format!("{ticket}.req");
            cache.put(&request, &serde_json::to_vec(&source)?)?;
            cache.trim(CAPACITY, &[&request])?;
            Ok(json!({"ticket":ticket}))
        }
        [action, ticket, id, number] if action == "load" => {
            Cache::open()?.load(&Job::new(token(id)?)?, ticket, number.parse()?)
        }
        _ => Err("无效预览操作".into()),
    }
}

#[cfg(test)]
pub fn measure_previews(target: &str, pid: u32, descriptors: &[u32]) -> Result<()> {
    use std::{collections::HashSet, process::Command, time::Instant};
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessHandleCount};
    if descriptors.len() != 100 || descriptors.iter().collect::<HashSet<_>>().len() != 100 {
        return Err("expected 100 distinct fixture files".into());
    }
    let release =
        PathBuf::from(std::env::var_os("PORTHOLE_TEST_EXE").ok_or("missing Release path")?);
    let stamp = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)?
        .as_nanos();
    let directory = std::env::temp_dir()
        .canonicalize()?
        .join(format!("porthole-b09-{stamp}"));
    fs::create_dir(&directory)?;
    let stage = directory.join("mods/porthole");
    fs::create_dir_all(&stage)?;
    let exe = stage.join("porthole.exe");
    fs::copy(&release, &exe)?;
    let loader = release.with_file_name("WebView2Loader.dll");
    if loader.try_exists()? {
        fs::copy(loader, stage.join("WebView2Loader.dll"))?;
    }
    let cache = Cache(directory.join(PREFIX));
    fs::create_dir_all(&cache.0)?;
    let mut report = File::create(directory.join("previews.csv"))?;
    writeln!(report, "number,elapsedMs,bytes,handles")?;
    let mut assets = HashSet::new();
    let mut durations = Vec::new();
    let mut counts = Vec::new();
    let start = Instant::now();
    let mut total = 0;
    for (index, descriptor) in descriptors.iter().enumerate() {
        let begin = Instant::now();
        let ticket = format!("{:032x}", stamp + index as u128);
        let job = Job::new(&ticket)?;
        let source = remote::fixture(&job, target, pid, *descriptor)?
            .ok_or("test target must be registered in Herdr Machines")?;
        cache.put(&format!("{ticket}.req"), &serde_json::to_vec(&source)?)?;
        let output = Command::new(&exe)
            .args(["preview", "load", &ticket, &ticket, "1"])
            .output()?;
        if !output.status.success() {
            return Err(String::from_utf8_lossy(&output.stderr).into_owned().into());
        }
        let data: Value = serde_json::from_slice(&output.stdout)?;
        let name = data["asset"]
            .as_str()
            .and_then(|value| value.strip_prefix(PREFIX))
            .ok_or("missing PNG")?;
        let size = data["size"].as_u64().ok_or("missing byte count")?;
        if data["cached"] != false
            || data["width"] != 800
            || data["height"] != 600
            || !assets.insert(name.to_owned())
            || cache.path(name)?.metadata()?.len() != size
        {
            return Err(format!("unexpected remote preview at index {index}").into());
        }
        total += size;
        let elapsed = begin.elapsed().as_millis();
        let mut handles = 0;
        if unsafe { GetProcessHandleCount(GetCurrentProcess(), &mut handles) } == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        counts.push(handles);
        durations.push(elapsed);
        writeln!(report, "{},{elapsed},{size},{handles}", index + 1)?;
    }
    let elapsed = start.elapsed();
    durations.sort_unstable();
    eprintln!(
        "100 unique Core previews: {elapsed:?}, {total} bytes, median {} ms, p95 {} ms, parent handles {}..{}",
        (durations[49] + durations[50]) as f64 / 2.0,
        durations[94],
        counts.iter().min().unwrap(),
        counts.iter().max().unwrap()
    );
    eprintln!("Timing: {}", directory.join("previews.csv").display());
    cache.trim(0, &[])?;
    fs::remove_file(cache.0.join(".lock"))?;
    fs::remove_dir(cache.0)?;
    fs::remove_file(exe)?;
    let staged_loader = stage.join("WebView2Loader.dll");
    if staged_loader.try_exists()? {
        fs::remove_file(staged_loader)?;
    }
    fs::remove_dir(stage)?;
    Ok(())
}

#[cfg(test)]
pub fn verify_fixture(target: &str, pid: u32, descriptor: u32) -> Result<()> {
    let ticket = format!("{:032x}", std::process::id());
    let job = Job::new(&ticket)?;
    let Some(source) = remote::fixture(&job, target, pid, descriptor)? else {
        eprintln!("Core preview skipped: target not registered in Herdr Machines");
        return Ok(());
    };
    let directory = std::env::temp_dir()
        .canonicalize()?
        .join(format!("porthole-preview-test-{ticket}"));
    fs::create_dir(&directory)?;
    let cache = Cache(directory);
    cache.put(&format!("{ticket}.req"), &serde_json::to_vec(&source)?)?;
    let first = cache.load(&job, &ticket, 1)?;
    assert_eq!(first["width"], 1);
    assert_eq!(first["size"], 9 * 1024 * 1024);
    assert_eq!(first["cached"], false);
    let repeated = cache.load(&job, &ticket, 1)?;
    assert_eq!(first["asset"], repeated["asset"]);
    assert_eq!(repeated["cached"], true);
    cache.trim(0, &[])?;
    fs::remove_file(cache.0.join(".lock"))?;
    fs::remove_dir(cache.0)?;
    eprintln!("verified 9 MiB Core transfer, PNG validation and metadata cache hit");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn eviction_keeps_current_and_ignores_unrelated_files() -> Result<()> {
        let folder = std::env::temp_dir().join(format!("porthole-cache-{}", std::process::id()));
        fs::create_dir(&folder)?;
        let cache = Cache(folder);
        let old = format!("{}.png", digest(b"old"));
        let new = format!("{}.png", digest(b"new"));
        cache.put(&old, b"old")?;
        cache.put(&new, b"new")?;
        let unrelated = cache.0.join("keep.txt");
        fs::write(&unrelated, "unrelated")?;
        assert!(cache.path("../keep.txt").is_err());
        assert_eq!(cache.trim(3, &[&new])?, 1);
        assert!(!cache.path(&old)?.exists());
        assert_eq!(cache.read(&new, 3)?, b"new");
        assert!(unrelated.exists());
        fs::remove_file(unrelated)?;
        fs::remove_file(cache.path(&new)?)?;
        fs::remove_dir(&cache.0)?;
        Ok(())
    }
    #[test]
    fn cancellation_before_io() -> Result<()> {
        let id = format!("{:032x}", std::process::id());
        let job = Job::new(&id)?;
        run(&["cancel".to_owned(), id])?;
        assert!(job.check().is_err());
        Ok(())
    }
}
