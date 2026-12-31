//! A receipt for a mount created by dap. Its contents can veto an unmount,
//! but never supply a path or a device name to a privileged command.
use super::{Block, Mount, Volumes};
use crate::{files, usb::Usb};
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    fs, io,
    os::unix::fs::{DirBuilderExt, MetadataExt},
    path::{Path, PathBuf},
};

#[derive(Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Record {
    boot_id: String,
    uid: u32,
    usb: String,
    root: PathBuf,
    mount_id: u64,
    dev: u64,
    connection: Option<String>,
}

impl Record {
    fn current(uid: u32, usb: &Usb, m: &Mount, disk: Option<&Block>) -> Result<Self> {
        let boot = fs::read_to_string("/proc/sys/kernel/random/boot_id")
            .context("无法核对系统启动标识。")?;
        ensure!(!boot.trim().is_empty(), "缺少系统启动标识。");
        Ok(Self {
            boot_id: boot.trim().into(),
            uid,
            usb: usb.key()?,
            root: m.root.clone(),
            mount_id: m.id,
            dev: m.dev,
            connection: disk.and_then(|b| b.connection.clone()),
        })
    }
}

fn private(path: &Path, directory: bool) -> Result<bool> {
    let meta = match path.symlink_metadata() {
        Ok(meta) => meta,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e.into()),
    };
    // SAFETY: getuid only reads the calling user's numeric ID.
    let owner = unsafe { libc::getuid() };
    ensure!(
        (if directory {
            meta.is_dir()
        } else {
            meta.is_file()
        }) && meta.uid() == owner
            && meta.mode() & 0o077 == 0,
        "挂载登记的类型、属主或权限异常，请核对 {}。",
        path.display()
    );
    Ok(true)
}

impl Volumes<'_> {
    fn record_path(&self, usb: &Usb) -> Result<PathBuf> {
        Ok(self.records.join(format!("{}.json", usb.key()?)))
    }

    pub(super) fn register(&self, uid: u32, disk: &Block, m: &Mount) -> Result<()> {
        if !private(&self.records, true)? {
            fs::DirBuilder::new().mode(0o700).create(&self.records)?;
        }
        let path = self.record_path(&disk.usb)?;
        private(&path, false)?;
        let record = Record::current(uid, &disk.usb, m, Some(disk))?;
        files::replace(&path, &serde_json::to_vec(&record)?)?;
        ensure!(
            self.registered(uid, &disk.usb, m, Some(disk))?,
            "挂载登记丢失。"
        );
        Ok(())
    }

    pub(super) fn registered(
        &self,
        uid: u32,
        usb: &Usb,
        m: &Mount,
        live: Option<&Block>,
    ) -> Result<bool> {
        let path = self.record_path(usb)?;
        if !private(&self.records, true)? || !private(&path, false)? {
            return Ok(false);
        }
        let mut saved: Record =
            serde_json::from_slice(&files::read(&path, None, 4096)?).context("挂载登记损坏。")?;
        // Once unplugged, the old USB connection cannot be queried again.
        if live.is_none() {
            saved.connection = None;
        }
        ensure!(
            saved == Record::current(uid, usb, m, live)?,
            "挂载登记与当前设备或挂载记录不符。"
        );
        Ok(true)
    }

    pub(super) fn forget(&self, usb: &Usb) -> Result<()> {
        fs::remove_file(self.record_path(usb)?).context("已卸载，但未能移除本机挂载登记。")
    }
}
