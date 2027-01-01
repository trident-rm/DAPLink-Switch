use crate::config::{Config, Target};
use anyhow::{ensure, Context, Result};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Port {
    pub root: PathBuf,
    pub usb: crate::usb::Usb,
    pub connection: Option<String>,
    #[cfg(target_os = "linux")]
    pub diskseq: Option<u64>,
    pub identity: String,
    pub arrival: u64,
    pub dev: Option<u64>,
    pub readonly: bool,
}

impl Port {
    pub fn verify_marker(&self) -> Result<()> {
        let data = read(&self.root.join("README.TXT"), self.dev, 4096)?;
        ensure!(
            crate::config::marker(&data),
            "未读到 Horco CMSIS-DAP V208 标识。"
        );
        Ok(())
    }
    pub fn path(&self) -> PathBuf {
        self.root.join("CONF.TXT")
    }
    pub fn bytes(&self) -> Result<Vec<u8>> {
        read(&self.path(), self.dev, 4096)
    }
    pub fn config(&self) -> Result<Config> {
        self.verify_marker()?;
        crate::config::parse(&self.bytes()?)
    }
}

// Opening the probe's CONF.TXT must never create or truncate it.
fn open(path: &Path, write: bool, create_lock: bool, dev: Option<u64>) -> Result<File> {
    let mut opt = OpenOptions::new();
    opt.read(true).write(write).create(create_lock);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opt.mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_FLAG_OPEN_REPARSE_POINT, FILE_FLAG_WRITE_THROUGH,
        };
        opt.custom_flags(
            FILE_FLAG_OPEN_REPARSE_POINT | if write { FILE_FLAG_WRITE_THROUGH } else { 0 },
        );
        if write {
            opt.share_mode(0);
        }
    }
    let file = opt
        .open(path)
        .with_context(|| format!("无法打开 {}", path.display()))?;
    let meta = file.metadata()?;
    ensure!(meta.is_file(), "仅允许访问普通文件。");
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        ensure!(
            meta.file_attributes() & 0x400 == 0 && dev.is_none(),
            "不允许重解析点。"
        );
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        ensure!(dev.is_none_or(|id| meta.dev() == id), "挂载卷已变化。");
        if write {
            // SAFETY: the descriptor is borrowed for this call and closed by File.
            use std::os::fd::AsRawFd;
            let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
            if rc != 0 {
                return Err(std::io::Error::last_os_error())
                    .context("文件无法锁定，请检查是否有其他操作。");
            }
        }
    }
    Ok(file)
}

pub fn locked_conf(p: &Port) -> Result<File> {
    open(&p.path(), true, false, p.dev)
}

pub struct SessionLock {
    _file: File,
}

#[cfg(unix)]
impl Drop for SessionLock {
    fn drop(&mut self) {
        use std::os::fd::AsRawFd;
        // A concurrent clipboard helper may inherit the descriptor until exec.
        // Unlock here so the next operation needn't wait for the last close.
        // SAFETY: the guard still owns the open file for the duration of flock.
        unsafe { libc::flock(self._file.as_raw_fd(), libc::LOCK_UN) };
    }
}

pub fn session_lock(home: &Path) -> Result<SessionLock> {
    fs::create_dir_all(home)?;
    let file = open(&home.join("switch.lock"), true, true, None)
        .context("另一窗口可能正在操作，请稍后再试。")?;
    Ok(SessionLock { _file: file })
}

pub fn read_fd(f: &mut File, limit: usize) -> Result<Vec<u8>> {
    let size = f.metadata()?.len();
    ensure!(size <= limit as u64, "文件长度异常。");
    f.rewind()?;
    let mut data = Vec::with_capacity(size as usize);
    f.take(size + 1).read_to_end(&mut data)?;
    ensure!(
        data.len() as u64 == size && f.metadata()?.len() == size,
        "文件长度变化或读取不完整。"
    );
    Ok(data)
}

pub fn read(path: &Path, dev: Option<u64>, limit: usize) -> Result<Vec<u8>> {
    read_fd(&mut open(path, false, false, dev)?, limit)
}

fn staged(path: &Path, data: &[u8]) -> Result<tempfile::NamedTempFile> {
    let dir = path.parent().context("缺少本机目录。")?;
    fs::create_dir_all(dir)?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    tmp.write_all(data)?;
    tmp.as_file().sync_all()?;
    ensure!(
        read_fd(tmp.as_file_mut(), data.len())? == data,
        "本机文件校验失败。"
    );
    Ok(tmp)
}

pub fn save(path: &Path, data: &[u8]) -> Result<()> {
    staged(path, data)?.persist_noclobber(path)?;
    ensure!(
        read(path, None, data.len())? == data,
        "本机文件回读不一致。"
    );
    Ok(())
}

// Only for replaceable local files. Never replace a probe's CONF.TXT.
pub fn replace(path: &Path, data: &[u8]) -> Result<()> {
    staged(path, data)?.persist(path)?;
    Ok(())
}

fn latest(dir: &Path) -> Result<Option<PathBuf>> {
    if !dir.try_exists()? {
        return Ok(None);
    }
    let mut last = None;
    for item in fs::read_dir(dir)? {
        let path = item?.path();
        if path.extension().is_some_and(|x| x == "txt") && last.as_ref().is_none_or(|x| &path > x) {
            last = Some(path);
        }
    }
    Ok(last)
}

#[derive(Default, Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Undo {
    #[serde(rename = "UndoMode")]
    pub mode: Option<String>,
    #[serde(rename = "UndoAddress")]
    pub address: Option<String>,
    #[serde(rename = "UndoRate")]
    pub rate: Option<String>,
}

impl Undo {
    pub fn target(&self) -> Option<Target<'_>> {
        Some(Target {
            mode: self.mode.as_deref()?,
            address: self.address.as_deref()?,
            rate: self.rate.as_deref(),
        })
    }
}

// The file itself is always an exact copy of CONF.TXT. Its name identifies
// the connection and the fields owned by this operation.
pub fn previous(dir: &Path, connection: Option<&str>, current: &Config) -> Option<Undo> {
    let connection = connection?;
    let path = latest(dir).ok()??;
    let name = path.file_name()?.to_str()?;
    let before = crate::config::parse(&read(&path, None, 4096).ok()?).ok()?;
    let fixed = !name.ends_with("-keep.txt");
    if fixed
        && (!crate::config::known_rate(&before.rate) || !crate::config::known_rate(&current.rate))
    {
        return None;
    }
    let target = Target {
        mode: &current.mode,
        address: &current.address,
        rate: fixed.then_some(&current.rate),
    };
    (name.ends_with(&record(connection, &before, target))
        && !target.matches(&before.mode, &before.address, &before.rate))
    .then(|| Undo {
        mode: Some(before.mode),
        address: Some(before.address),
        rate: fixed.then_some(before.rate),
    })
}

fn record(connection: &str, old: &Config, target: Target<'_>) -> String {
    // Legacy records always went from master to master.
    let modes = if old.mode == "master" && target.mode == "master" {
        String::new()
    } else {
        format!("{}-to-{}_", old.mode, target.mode)
    };
    let prev = if target.rate.is_some() {
        &old.rate
    } else {
        "keep"
    };
    format!(
        "_{connection}_{modes}{}-{prev}_to_{}-{}.txt",
        old.address,
        target.address,
        target.rate.unwrap_or("keep")
    )
}

pub fn backup(
    dir: &Path,
    connection: Option<&str>,
    old: &Config,
    target: Target<'_>,
    data: &[u8],
) -> Result<PathBuf> {
    let suffix = record(connection.unwrap_or("unknown"), old, target);
    // The session lock serializes writers, even when the wall clock repeats
    // or moves backwards. Preserve a strictly increasing filename prefix.
    let mut stamp = u64::try_from(SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos())?;
    if let Some(prev) = latest(dir)? {
        let last = prev
            .file_name()
            .and_then(|n| n.to_str())
            .and_then(|s| s.split_once('_'))
            .filter(|(prefix, _)| prefix.len() == 20)
            .and_then(|(prefix, _)| prefix.parse::<u64>().ok())
            .context("无法确认备份顺序，请核对备份目录。")?;
        stamp = stamp.max(last.checked_add(1).context("备份编号已达上限。")?);
    }
    let path = dir.join(format!("{stamp:020}{suffix}"));
    save(&path, data).context("备份失败，已停止切换。")?;
    Ok(path)
}

#[cfg(unix)]
#[test]
fn session_lock_ends_even_if_a_child_inherited_the_descriptor() -> Result<()> {
    let home = tempfile::tempdir()?;
    let lock = session_lock(home.path())?;
    // A descriptor inherited between fork and exec shares the same open file.
    let inherited = lock._file.try_clone()?;
    assert!(session_lock(home.path()).is_err());
    drop(lock);
    let _next = session_lock(home.path())?;
    drop(inherited);
    Ok(())
}
