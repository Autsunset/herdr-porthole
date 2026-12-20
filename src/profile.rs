use crate::{Result, input};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{Read, Write},
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
};

#[derive(Serialize, Deserialize, Default)]
pub struct Library {
    pub bookmarks: Vec<String>,
    pub history: Vec<String>,
}

impl Library {
    pub fn visit(&mut self, url: &str) {
        if input::page(url).is_err() {
            return;
        }
        self.history.retain(|address| address != url);
        self.history.insert(0, url.to_owned());
        self.history.truncate(200);
    }
    pub fn toggle(&mut self, url: &str) {
        if let Some(index) = self.bookmarks.iter().position(|address| address == url) {
            self.bookmarks.remove(index);
        } else if input::page(url).is_ok() && self.bookmarks.len() < 256 {
            self.bookmarks.insert(0, url.to_owned());
        }
    }
}

pub fn key(identity: &str, target: &str) -> Result<String> {
    let mut digest = Sha256::new();
    digest.update(identity.as_bytes());
    digest.update([0]);
    digest.update(input::destination(target)?.as_bytes());
    Ok(format!("{:x}", digest.finalize()))
}

pub fn local_key() -> String {
    format!("{:x}", Sha256::digest(b"Porthole local browser"))
}

fn root() -> Result<PathBuf> {
    let base = PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or("缺少 LOCALAPPDATA")?);
    if !base.is_absolute() {
        return Err("本地数据目录无效".into());
    }
    let mut current = base.canonicalize()?;
    for name in ["Porthole", "profiles"] {
        let path = current.join(name);
        fs::create_dir_all(&path)?;
        if path.symlink_metadata()?.file_attributes() & 0x400 != 0
            || path.canonicalize()?.parent() != Some(&current)
        {
            return Err("拒绝使用链接数据目录".into());
        }
        current = path;
    }
    Ok(current)
}

fn valid_key(id: &str) -> bool {
    id.len() == 64 && id.bytes().all(|b| b.is_ascii_hexdigit())
}

fn lock(root: &Path, id: &str) -> Result<File> {
    if !valid_key(id) {
        return Err("无效的主机标识".into());
    }
    let handle = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(root.join(format!("{id}.lock")))?;
    handle
        .try_lock()
        .map_err(|_| "浏览数据正在使用，请先关闭该主机的浏览器窗口")?;
    Ok(handle)
}

fn verify(root: &Path, id: &str) -> Result<PathBuf> {
    let path = root.join(id);
    if path.symlink_metadata()?.file_attributes() & 0x400 != 0
        || path.canonicalize()?.parent() != Some(root)
        || fs::read_to_string(path.join("porthole.id"))? != id
    {
        return Err("拒绝使用非 Porthole 管理的浏览目录".into());
    }
    Ok(path)
}

pub struct Profile {
    _guard: File,
    directory: PathBuf,
}

impl Profile {
    pub fn open(id: &str) -> Result<Self> {
        Self::at(&root()?, id)
    }
    fn at(root: &Path, id: &str) -> Result<Self> {
        let guard = lock(root, id)?;
        let path = root.join(id);
        if !path.try_exists()? {
            fs::create_dir(&path)?;
            fs::write(path.join("porthole.id"), id)?;
        }
        let directory = verify(root, id)?;
        let udf = directory.join("WebView2");
        if udf.try_exists()? && udf.symlink_metadata()?.file_attributes() & 0x400 != 0 {
            return Err("WebView2 数据目录不能是链接".into());
        }
        Ok(Self {
            _guard: guard,
            directory,
        })
    }
    pub fn path(&self) -> PathBuf {
        self.directory.join("WebView2")
    }
    pub fn load(&self) -> Result<Library> {
        let path = self.directory.join("library.json");
        if !path.try_exists()? {
            return Ok(Library::default());
        }
        let reader = File::open(path)?.take(8 * 1024 * 1024);
        let library: Library = serde_json::from_reader(reader)?;
        if library.history.len() > 200
            || library.bookmarks.len() > 256
            || library
                .history
                .iter()
                .chain(&library.bookmarks)
                .any(|url| input::page(url).is_err())
        {
            return Err("浏览记录无效".into());
        }
        Ok(library)
    }
    pub fn save(&self, library: &Library) -> Result<()> {
        let path = self.directory.join("library.tmp");
        if path.try_exists()? {
            fs::remove_file(&path)?;
        }
        let mut file = File::create_new(&path)?;
        file.write_all(&serde_json::to_vec(library)?)?;
        file.sync_all()?;
        drop(file);
        fs::rename(path, self.directory.join("library.json"))?;
        Ok(())
    }
}

pub fn clear(selected: Option<&str>) -> Result<usize> {
    clear_at(&root()?, selected)
}

fn clear_at(root: &Path, selected: Option<&str>) -> Result<usize> {
    let mut targets = Vec::new();
    for entry in fs::read_dir(root)? {
        let name = entry?.file_name();
        let id = name.to_string_lossy();
        if !valid_key(&id) || selected.is_some_and(|key| key != id) {
            continue;
        }
        targets.push((lock(root, &id)?, verify(root, &id)?));
    }
    for (_, directory) in &targets {
        if directory.canonicalize()?.parent() != Some(root) {
            return Err("浏览数据目录已变化".into());
        }
        fs::remove_dir_all(directory)?;
    }
    Ok(targets.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn separate_profiles_and_guarded_clear() -> Result<()> {
        let root = std::env::temp_dir()
            .canonicalize()?
            .join(format!("porthole-store-{}", std::process::id()));
        fs::create_dir(&root)?;
        let first = key("a", "alice@dev")?;
        let second = key("b", "alice@dev")?;
        assert_ne!(first, second);
        assert_ne!(first, key("a", "bob@dev")?);
        let profile = Profile::at(&root, &first)?;
        let mut library = profile.load()?;
        library.toggle("https://localhost/");
        library.visit("https://localhost/");
        library.visit("https://localhost/");
        profile.save(&library)?;
        assert!(clear_at(&root, None).is_err());
        drop(profile);
        assert_eq!(Profile::at(&root, &first)?.load()?.history.len(), 1);
        assert!(Profile::at(&root, &second)?.load()?.bookmarks.is_empty());
        assert_eq!(clear_at(&root, Some(&first))?, 1);
        assert!(root.join(&second).exists());
        assert_eq!(clear_at(&root, None)?, 1);
        for id in [first, second] {
            fs::remove_file(root.join(format!("{id}.lock")))?;
        }
        fs::remove_dir(root)?;
        Ok(())
    }
}
