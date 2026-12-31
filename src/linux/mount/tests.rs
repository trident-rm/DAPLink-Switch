//! Synthetic sysfs and mountinfo only. No real block nodes or sudo calls.
use super::*;
use crate::engine::Demo;
use std::os::unix::fs::symlink;

pub(super) const SN: &str = "0123ABCD";
pub(super) const UID: u32 = 1000;
const MOUNT: Request = Request::Mount {
    no_auto_unmount: false,
};
const NO_CLEANUP: Request = Request::Mount {
    no_auto_unmount: true,
};

pub(super) struct Fixture {
    pub(super) tmp: tempfile::TempDir,
    pub(super) sys: PathBuf,
    pub(super) table: PathBuf,
    pub(super) dev: u64,
}

impl Fixture {
    pub(super) fn new() -> Result<Self> {
        let tmp = tempfile::tempdir()?;
        let sys = tmp.path().join("sys");
        let table = tmp.path().join("mountinfo");
        fs::create_dir(&sys)?;
        fs::write(&table, "")?;
        let dev = tmp.path().metadata()?.dev();
        let f = Self {
            tmp,
            sys,
            table,
            dev,
        };
        f.add("1-1", "sda", dev, SN)?;
        Ok(f)
    }

    pub(super) fn add(&self, usb: &str, node: &str, dev: u64, serial: &str) -> Result<()> {
        let parent = self.tmp.path().join(usb);
        let path = parent.join("host/block").join(node);
        fs::create_dir_all(&path)?;
        fs::write(parent.join("idVendor"), "faed")?;
        fs::write(parent.join("idProduct"), "4873")?;
        fs::write(parent.join("serial"), serial)?;
        symlink(path, self.sys.join(key(dev)))?;
        Ok(())
    }

    pub(super) fn select(&self, filter: &Filter) -> Result<Block> {
        self.volumes()
            .target(MOUNT, filter, UID)?
            .disk
            .context(NO_DISK)
    }

    pub(super) fn volumes(&self) -> Volumes<'_> {
        Volumes {
            sys: &self.sys,
            table: &self.table,
            run: self.tmp.path(),
            records: self.tmp.path().join("mounts"),
        }
    }

    pub(super) fn managed(&self) -> PathBuf {
        self.tmp
            .path()
            .join("daplink-switch-1000-FAED-4873-0123ABCD-1-1")
    }

    pub(super) fn mounted(&self, root: &Path) -> Result<()> {
        let demo = Demo::create(self.tmp.path())?;
        fs::rename(demo.0, root)?;
        fs::write(
            &self.table,
            format!(
                "52 2 {} / {} rw - vfat /dev/sda rw\n",
                key(self.dev),
                root.display()
            ),
        )?;
        Ok(())
    }

    // Simulate a previous connection on the same bus, whose device 8:64
    // has since disappeared. Keep the new connection available for mount.
    pub(super) fn stale(&self, registered: bool) -> Result<()> {
        let v = self.volumes();
        let mut old = self.select(&Filter::default())?;
        old.dev = device_number("8:64").unwrap();
        old.connection = Some("previous".into());
        assert_ne!(old.dev, self.dev);
        fs::write(
            &self.table,
            format!(
                "776 768 8:64 / {} ro,nosuid,nodev,noexec master:264 - vfat /dev/sde rw,uid=1000\n",
                self.managed().display()
            ),
        )?;
        if registered {
            v.register(UID, &old, &v.table()?[0])?;
        }
        Ok(())
    }

    fn rejected(&self, request: Request, filter: &Filter) -> String {
        let error = self
            .volumes()
            .change(request, filter, UID, |_, _, _| {
                panic!("unexpected mount or unmount command")
            })
            .unwrap_err();
        format!("{error:#}")
    }
}

pub(super) fn serial(sn: &str) -> Filter {
    Filter {
        serial: Some(sn.into()),
        ..Filter::default()
    }
}

#[test]
fn same_serial_different_ports_have_separate_mounts() -> Result<()> {
    let f = Fixture::new()?;
    f.add("1-2", "sdb", f.dev + 1, SN)?;
    let disks = candidates(&f.sys)?;
    assert!(f.select(&serial(SN)).is_err());
    let filter = Filter {
        bus_id: Some("1-2".into()),
        vid: Some("faed".into()),
        pid: Some("4873".into()),
        ..serial(SN)
    };
    assert_eq!(f.select(&filter)?.dev, f.dev + 1);
    assert_ne!(disks[0].usb.key()?, disks[1].usb.key()?);
    Ok(())
}

pub(super) fn key(dev: u64) -> String {
    format!("{}:{}", libc::major(dev), libc::minor(dev))
}

#[test]
fn restart_only_restores_a_unique_unmounted_new_connection() -> Result<()> {
    let f = Fixture::new()?;
    f.add("1-2", "sdb", f.dev + 1, SN)?;
    let v = f.volumes();
    let mut disks = candidates(&f.sys)?;
    let old = Port {
        usb: disks[0].usb.clone(),
        connection: Some("before".into()),
        root: f.managed(),
        ..Default::default()
    };
    assert_eq!(v.root(UID, &old.usb)?, old.root);
    assert_ne!(v.root(UID + 1, &old.usb)?, old.root);
    disks[1].connection = Some("other port".into());
    assert_eq!(v.restart_disk(&old, &disks[1..])?, None);
    assert_eq!(v.restart_disk(&old, &disks)?, None);
    disks[0].connection = old.connection.clone();
    assert_eq!(v.restart_disk(&old, &disks)?, None);
    disks[0].connection = Some("after".into());
    assert_eq!(v.restart_disk(&old, &disks)?, Some(disks[0].clone()));
    disks.push(disks[0].clone());
    assert!(v.restart_disk(&old, &disks).is_err());
    disks.pop();
    f.mounted(&old.root)?;
    assert_eq!(v.restart_disk(&old, &disks)?, None);
    Ok(())
}

#[test]
fn cli_restart_requires_the_written_mount_and_an_intact_registration() -> Result<()> {
    let f = Fixture::new()?;
    let v = f.volumes();
    let disk = f.select(&Filter::default())?;
    let attached = v
        .remount(&disk, UID, |_, _, root| f.mounted(root))?
        .unwrap();
    let mut stale = attached.port.clone();
    stale.arrival += 1;
    let unexpected = |_: Action, _: Option<&Block>, _: &Path| -> Result<()> {
        panic!("must not detach another mount")
    };
    assert!(v.unmount_for_restart(&stale, UID, unexpected).is_err());
    let mut other = disk.clone();
    other.connection = Some("previous".into());
    v.register(UID, &other, &attached.mount)?;
    assert!(v
        .unmount_for_restart(&attached.port, UID, unexpected)
        .is_err());
    v.register(UID, &disk, &attached.mount)?;
    v.unmount_for_restart(&attached.port, UID, |op, live, root| {
        assert_eq!(op, Action::Unmount);
        assert_eq!(live, Some(&disk));
        assert_eq!(root, f.managed());
        Ok(fs::write(&f.table, "")?)
    })?;
    assert!(v.table()?.is_empty());
    assert_eq!(fs::read_dir(&v.records)?.count(), 0);
    f.stale(true)?;
    assert!(v
        .unmount_for_restart(&attached.port, UID, unexpected)
        .is_err());
    assert!(v.remount(&disk, UID, unexpected).is_err());
    assert_eq!(v.table()?.len(), 1);
    Ok(())
}

#[test]
fn select_whole_disk_or_unique_partition_by_usb_serial() -> Result<()> {
    let f = Fixture::new()?;
    assert_eq!(f.select(&Filter::default())?.dev, f.dev);
    f.add("1-1", "sda/sda1", f.dev + 1, SN)?;
    assert_eq!(f.select(&Filter::default())?.dev, f.dev + 1);
    f.add("1-2", "sdb", f.dev + 2, "12345678")?;
    assert!(f.select(&Filter::default()).is_err());
    assert!(f.select(&serial("00000000")).is_err());
    assert_eq!(f.select(&serial(SN))?.dev, f.dev + 1);
    let msg = hint(&f.sys, &[]);
    assert!(msg.contains("--serial") && msg.contains(SN) && msg.contains("12345678"));
    f.add("1-1", "sda/sda2", f.dev + 3, SN)?;
    assert!(f.select(&serial(SN)).is_err());
    fs::write(f.tmp.path().join("1-1/idProduct"), "1234")?;
    assert_eq!(f.select(&Filter::default())?.usb.serial, "12345678");
    fs::write(f.tmp.path().join("1-2/serial"), "../../oops")?;
    assert!(candidates(&f.sys)?.is_empty());
    assert!(hint(&f.sys, &[]).contains("usbipd"));
    Ok(())
}

#[test]
fn only_a_fresh_mount_of_the_expected_connection_returns_its_identity() -> Result<()> {
    let f = Fixture::new()?;
    let v = f.volumes();
    let all = Filter::default();
    let disk = f.select(&all)?;
    let mut replaced = disk.clone();
    replaced.connection = Some("earlier".into());
    assert!(v
        .apply(MOUNT, &all, UID, Some(&replaced), |_, _, _| {
            panic!("device changed between discovery and mounting")
        })
        .is_err());
    let (_, mounted) = v.apply(MOUNT, &all, UID, Some(&disk), |_, _, root| f.mounted(root))?;
    assert_eq!(mounted.as_ref().map(|a| &a.mount), v.table()?.first());
    let (_, reused) = v.apply(MOUNT, &all, UID, Some(&disk), |_, _, _| panic!("reuse"))?;
    assert!(reused.is_none());
    Ok(())
}

#[test]
fn mount_reuse_and_unmount_only_the_dedicated_volume() -> Result<()> {
    let f = Fixture::new()?;
    let v = f.volumes();
    assert!(hint(&f.sys, &[]).contains("dap mount"));
    let result = v.change(MOUNT, &serial(SN), UID, |op, b, root| {
        assert_eq!(op, Action::Mount);
        assert_eq!(b.unwrap().dev, f.dev);
        assert_eq!(root, f.managed());
        f.mounted(root)
    })?;
    assert!(result.changed);
    assert_eq!(fs::read_dir(&v.records)?.count(), 1);
    let ports = super::super::scan(&fs::read(&f.table)?, &f.sys)?;
    assert_eq!(ports.len(), 1);
    assert!(hint(&f.sys, &ports).is_empty());
    let reused = v.change(MOUNT, &Filter::default(), UID, |_, _, _| {
        panic!("already mounted")
    })?;
    assert!(!reused.changed);
    assert!(v
        .change(
            Request::Unmount,
            &Filter::default(),
            UID + 1,
            |_, _, _| panic!("other user")
        )
        .is_err());
    let result = v.change(Request::Unmount, &Filter::default(), UID, |op, _, root| {
        assert_eq!(op, Action::Unmount);
        assert_eq!(root, f.managed());
        fs::write(&f.table, "")?;
        Ok(())
    })?;
    assert!(result.changed);
    assert_eq!(fs::read_dir(&v.records)?.count(), 0);
    assert!(v
        .change(Request::Unmount, &Filter::default(), UID, |_, _, _| panic!(
            "already detached"
        ))
        .is_err());
    Ok(())
}

#[test]
fn unplugged_probe_can_be_unmounted_without_an_online_device() -> Result<()> {
    let f = Fixture::new()?;
    let v = f.volumes();
    let all = Filter::default();
    v.change(NO_CLEANUP, &all, UID, |op, _, root| {
        assert_eq!(op, Action::Mount);
        f.mounted(root)
    })?;
    let file = fs::read_dir(&v.records)?.next().unwrap()?.path();
    assert_eq!(file.metadata()?.mode() & 0o077, 0);
    assert_eq!(v.records.metadata()?.mode() & 0o077, 0);
    fs::remove_file(f.sys.join(key(f.dev)))?;
    assert!(f.rejected(MOUNT, &all).contains(NO_DISK));
    assert!(f
        .rejected(Request::Unmount, &serial("87654321"))
        .contains(NO_DISK));
    let result = v.change(Request::Unmount, &all, UID, |op, disk, root| {
        assert_eq!(op, Action::Unmount);
        assert!(disk.is_none());
        assert_eq!(root, f.managed());
        fs::write(&f.table, "")?;
        Ok(())
    })?;
    assert!(result.changed && result.message.contains("已清理"));
    assert!(!file.exists());
    Ok(())
}

#[test]
fn same_port_replug_cleans_only_the_registered_blocker_and_mounts_again() -> Result<()> {
    let f = Fixture::new()?;
    f.stale(true)?;
    let v = f.volumes();
    let all = Filter::default();
    assert!(f.rejected(NO_CLEANUP, &all).contains("已禁用"));
    let mut calls = Vec::new();
    let result = v.change(MOUNT, &all, UID, |op, disk, root| {
        calls.push(op);
        assert_eq!(root, f.managed());
        match op {
            Action::Unmount => {
                assert!(disk.is_none());
                fs::write(&f.table, "")?;
            }
            Action::Mount => {
                assert_eq!(disk.unwrap().dev, f.dev);
                f.mounted(root)?;
            }
        }
        Ok(())
    })?;
    assert_eq!(calls, [Action::Unmount, Action::Mount]);
    assert!(result.changed && result.message.contains("已清理") && result.message.contains("已将"));
    let disk = f.select(&all)?;
    assert!(v.registered(UID, &disk.usb, &v.table()?[0], Some(&disk))?);
    Ok(())
}

#[test]
fn unmount_after_same_port_replug_only_removes_the_previous_volume() -> Result<()> {
    let f = Fixture::new()?;
    f.stale(true)?;
    let v = f.volumes();
    let result = v.change(Request::Unmount, &serial(SN), UID, |op, disk, root| {
        assert_eq!(op, Action::Unmount);
        assert!(disk.is_none());
        assert_eq!(root, f.managed());
        fs::write(&f.table, "")?;
        Ok(())
    })?;
    assert!(result.changed && result.message.contains("已清理"));
    assert_eq!(f.select(&serial(SN))?.dev, f.dev);
    assert!(v.table()?.is_empty());
    assert_eq!(fs::read_dir(&v.records)?.count(), 0);
    Ok(())
}

#[test]
fn legacy_offline_mount_is_never_adopted_or_cleaned() -> Result<()> {
    let f = Fixture::new()?;
    let all = Filter::default();
    f.stale(false)?;
    for request in [MOUNT, Request::Unmount] {
        let msg = f.rejected(request, &all);
        assert!(msg.contains("登记") && msg.contains(f.managed().to_str().unwrap()));
    }
    fs::remove_file(f.sys.join(key(f.dev)))?;
    assert!(f.rejected(Request::Unmount, &all).contains("登记"));
    assert!(!f.volumes().records.exists());
    Ok(())
}

#[test]
fn healthy_legacy_mount_can_be_reused_and_explicitly_unmounted_without_registration() -> Result<()>
{
    let f = Fixture::new()?;
    let v = f.volumes();
    f.mounted(&f.managed())?;
    let all = Filter::default();
    let reuse = v.change(MOUNT, &all, UID, |_, _, _| panic!("reused"))?;
    assert!(!reuse.changed && !v.records.exists());
    v.change(Request::Unmount, &all, UID, |op, disk, _| {
        assert_eq!(op, Action::Unmount);
        assert!(disk.is_some());
        fs::write(&f.table, "")?;
        Ok(())
    })?;
    Ok(())
}

#[test]
fn reused_device_number_cannot_prove_a_mount_belongs_to_a_new_connection() -> Result<()> {
    let f = Fixture::new()?;
    let v = f.volumes();
    let all = Filter::default();
    f.mounted(&f.managed())?;
    let mut old = f.select(&all)?;
    old.connection = Some("previous".into());
    v.register(UID, &old, &v.table()?[0])?;
    for request in [MOUNT, Request::Unmount] {
        assert!(f.rejected(request, &all).contains("不符"));
    }

    // The same device number now appears on another port. Even valid,
    // readable V208 files at the old mount cannot authorize reuse.
    fs::remove_file(f.sys.join(key(f.dev)))?;
    f.add("1-2", "sdb", f.dev, SN)?;
    assert!(f.rejected(MOUNT, &all).contains("其他烧录器主机"));
    let old_port = Filter {
        bus_id: Some("1-1".into()),
        ..all
    };
    assert!(f.rejected(Request::Unmount, &old_port).contains("仍在使用"));
    Ok(())
}

#[test]
fn read_only_or_unreadable_live_mounts_are_never_auto_unmounted() -> Result<()> {
    let f = Fixture::new()?;
    let v = f.volumes();
    let all = Filter::default();
    v.change(MOUNT, &all, UID, |_, _, root| f.mounted(root))?;
    let original = fs::read_to_string(&f.table)?;
    fs::write(&f.table, original.replace("rw -", "ro -"))?;
    assert!(f.rejected(MOUNT, &all).contains("只读"));
    fs::write(&f.table, original)?;
    fs::remove_file(f.managed().join("CONF.TXT"))?;
    assert!(f.rejected(MOUNT, &all).contains("CONF.TXT"));
    assert_eq!(fs::read_dir(&v.records)?.count(), 1);
    Ok(())
}

#[test]
fn offline_candidates_use_the_full_filter_and_never_block_mount_on_another_bus() -> Result<()> {
    let f = Fixture::new()?;
    f.stale(true)?;
    fs::remove_file(f.sys.join(key(f.dev)))?;
    f.add("1-2", "sdb", f.dev, SN)?;
    let v = f.volumes();
    let ambiguous = f.rejected(Request::Unmount, &serial(SN));
    assert!(
        ambiguous.contains("1-1") && ambiguous.contains("1-2") && ambiguous.contains("--busid")
    );
    let old = fs::read_to_string(&f.table)?;
    v.change(MOUNT, &serial(SN), UID, |op, _, root| {
        assert_eq!(op, Action::Mount);
        assert_ne!(root, f.managed());
        f.mounted(root)?;
        fs::write(&f.table, format!("{old}{}", fs::read_to_string(&f.table)?))?;
        Ok(())
    })?;
    let filter = Filter {
        bus_id: Some("1-1".into()),
        vid: Some("faed".into()),
        pid: Some("4873".into()),
        ..serial(SN)
    };
    v.change(Request::Unmount, &filter, UID, |op, disk, root| {
        assert_eq!(op, Action::Unmount);
        assert_eq!(root, f.managed());
        assert!(disk.is_none());
        fs::write(&f.table, fs::read_to_string(&f.table)?.replace(&old, ""))?;
        Ok(())
    })?;
    assert_eq!(v.table()?.len(), 1);
    assert!(v.table()?[0].root.to_string_lossy().ends_with("-1-2"));
    Ok(())
}

#[test]
fn replaced_ambiguous_or_live_volumes_are_not_stale() -> Result<()> {
    let f = Fixture::new()?;
    f.stale(true)?;
    let all = Filter::default();
    let original = fs::read_to_string(&f.table)?;
    for changed in [
        original.replace("776 ", "777 "),
        original.replace("8:64", "8:80"),
        original.replace("vfat", "ext4"),
        original.replace(" / ", " /subdir "),
        format!("{original}{original}"),
        format!("{original}778 768 8:64 / /media/other rw - vfat /dev/sde rw\n"),
        format!("{original}incomplete record\n"),
    ] {
        fs::write(&f.table, changed)?;
        f.rejected(MOUNT, &all);
        f.rejected(Request::Unmount, &all);
    }
    fs::write(&f.table, &original)?;
    // A present device number, even a dangling link, is not proof of removal.
    symlink(f.tmp.path().join("gone"), f.sys.join("8:64"))?;
    assert!(f.rejected(MOUNT, &all).contains("8:64"));
    fs::create_dir(f.tmp.path().join("gone"))?;
    assert!(f.rejected(Request::Unmount, &all).contains("8:64"));
    fs::rename(&f.sys, f.tmp.path().join("missing"))?;
    f.rejected(Request::Unmount, &all);
    Ok(())
}

#[test]
fn invalid_registration_never_selects_a_path_or_authorizes_cleanup() -> Result<()> {
    let f = Fixture::new()?;
    f.stale(true)?;
    let v = f.volumes();
    let path = fs::read_dir(&v.records)?.next().unwrap()?.path();
    let original: serde_json::Value = serde_json::from_slice(&fs::read(&path)?)?;
    let all = Filter::default();
    for (field, value) in [
        ("boot_id", serde_json::json!("another-boot")),
        ("uid", serde_json::json!(UID + 1)),
        ("root", serde_json::json!("/media/other")),
        ("usb", serde_json::json!("FAED-4873-0123ABCD-1-2")),
        ("dev", serde_json::json!(1)),
        ("mount_id", serde_json::json!(777)),
    ] {
        let mut record = original.clone();
        record[field] = value;
        fs::write(&path, serde_json::to_vec(&record)?)?;
        assert!(f.rejected(MOUNT, &all).contains("不符"), "{field}");
        assert!(
            f.rejected(Request::Unmount, &all).contains("不符"),
            "{field}"
        );
    }
    fs::write(&path, "bad json")?;
    assert!(f.rejected(MOUNT, &all).contains("损坏"));
    fs::remove_file(&path)?;
    symlink(&f.table, &path)?;
    assert!(f.rejected(Request::Unmount, &all).contains("权限"));
    Ok(())
}

#[test]
fn failed_cleanup_stops_mount_and_retains_the_receipt() -> Result<()> {
    let f = Fixture::new()?;
    f.stale(true)?;
    let v = f.volumes();
    for busy in [true, false] {
        let err = v
            .change(MOUNT, &Filter::default(), UID, |op, _, _| {
                assert_eq!(op, Action::Unmount);
                if busy {
                    bail!("busy");
                }
                Ok(()) // A reported success without a change in mountinfo.
            })
            .unwrap_err();
        let msg = format!("{err:#}");
        assert!(msg.contains(f.managed().to_str().unwrap()));
        assert!(msg.contains(if busy { "busy" } else { "仍检测到" }));
        assert_eq!(fs::read_dir(&v.records)?.count(), 1);
    }
    Ok(())
}

#[test]
fn after_cleanup_recheck_online_target_and_report_partial_success() -> Result<()> {
    for change in ["disconnect", "ambiguous", "mount failure"] {
        let f = Fixture::new()?;
        f.stale(true)?;
        let v = f.volumes();
        let err = v
            .change(MOUNT, &Filter::default(), UID, |op, _, _| {
                if op == Action::Mount {
                    assert_eq!(change, "mount failure");
                    bail!("mount failed");
                }
                fs::write(&f.table, "")?;
                match change {
                    "disconnect" => fs::remove_file(f.sys.join(key(f.dev)))?,
                    "ambiguous" => f.add("1-2", "sdb", f.dev + 1, SN)?,
                    _ => (),
                }
                Ok(())
            })
            .unwrap_err();
        let msg = format!("{err:#}");
        assert!(msg.contains("已清理") && msg.contains("未能完成挂载"));
        assert_eq!(fs::read_dir(&v.records)?.count(), 0);
    }
    Ok(())
}

#[test]
fn registration_failure_rolls_back_only_the_mount_we_just_created() -> Result<()> {
    let f = Fixture::new()?;
    let v = f.volumes();
    fs::write(&v.records, "not a directory")?;
    let mut calls = Vec::new();
    let err = v
        .change(MOUNT, &Filter::default(), UID, |op, _, root| {
            calls.push(op);
            assert_eq!(root, f.managed());
            match op {
                Action::Mount => f.mounted(root)?,
                Action::Unmount => fs::write(&f.table, "")?,
            }
            Ok(())
        })
        .unwrap_err();
    assert_eq!(calls, [Action::Mount, Action::Unmount]);
    let msg = format!("{err:#}");
    assert!(msg.contains("登记") && msg.contains("已卸载"));
    assert_eq!(fs::read_to_string(&v.records)?, "not a directory");
    Ok(())
}

#[test]
fn mount_accepts_all_supported_modes_and_rejects_unknown_ones() -> Result<()> {
    let f = Fixture::new()?;
    let root = f.managed();
    f.mounted(&root)?;
    for mode in ["usb", "slave", "master", "unknown"] {
        fs::write(
            root.join("CONF.TXT"),
            format!("[base]\nmode={mode}\naddr=12345678\n"),
        )?;
        let result = f
            .volumes()
            .change(MOUNT, &Filter::default(), UID, |_, _, _| {
                panic!("volume is already mounted")
            });
        assert_eq!(result.is_ok(), mode != "unknown", "{mode}");
    }
    Ok(())
}

#[test]
fn never_detach_external_or_replaced_mounts() -> Result<()> {
    let f = Fixture::new()?;
    let v = f.volumes();
    let external = f.tmp.path().join("external");
    f.mounted(&external)?;
    assert!(
        !v.change(MOUNT, &Filter::default(), UID, |_, _, _| panic!("external"))
            .unwrap()
            .changed
    );
    assert!(v
        .change(Request::Unmount, &Filter::default(), UID, |_, _, _| panic!(
            "external"
        ))
        .is_err());
    fs::write(&f.table, "")?;
    let err = v
        .change(MOUNT, &Filter::default(), UID, |op, _, root| {
            assert_eq!(op, Action::Mount, "replacement must not be detached");
            fs::write(
                &f.table,
                format!(
                    "73 2 {} / {} rw - vfat /dev/sdb rw\n",
                    key(f.dev + 1),
                    root.display()
                ),
            )?;
            Ok(())
        })
        .unwrap_err();
    assert!(format!("{err:#}").contains("手动核对"));
    Ok(())
}

#[test]
fn invalid_new_mount_rolls_back_and_reports_cleanup_errors() -> Result<()> {
    for fail_cleanup in [false, true] {
        let f = Fixture::new()?;
        let mut calls = Vec::new();
        let err = f
            .volumes()
            .change(MOUNT, &Filter::default(), UID, |op, _, root| {
                calls.push(op);
                match op {
                    Action::Mount => {
                        f.mounted(root)?;
                        fs::write(root.join("CONF.TXT"), "invalid")?;
                    }
                    Action::Unmount if fail_cleanup => bail!("busy"),
                    Action::Unmount => fs::write(&f.table, "")?,
                }
                Ok(())
            })
            .unwrap_err();
        assert_eq!(calls, [Action::Mount, Action::Unmount]);
        let msg = format!("{err:#}");
        assert_eq!(msg.contains("已卸载"), !fail_cleanup);
        assert_eq!(msg.contains("busy"), fail_cleanup);
    }
    Ok(())
}

#[test]
fn privileged_arguments_are_bounded_and_scripts_never_prompt() {
    let device = Path::new("/dev/sda1");
    let target = Path::new("/run/daplink-switch-1000-FAED-4873-0123ABCD-1-1");
    let cmd = command(Some(device), target, UID, 1200, false);
    assert_eq!(cmd.get_program(), "/usr/bin/sudo");
    let args = cmd.get_args().collect::<Vec<_>>();
    assert_eq!(args[0], "-n");
    assert!(args.contains(&"/usr/bin/mount".as_ref()));
    assert!(args.contains(&"vfat,exfat".as_ref()));
    assert!(args.contains(&"rw,nosuid,nodev,noexec,uid=1000,gid=1200,umask=077".as_ref()));
    assert_eq!(
        args[args.len() - 2..],
        [device.as_os_str(), target.as_os_str()]
    );
    let cmd = command(None, target, UID, 1200, true);
    assert_eq!(
        cmd.get_args().collect::<Vec<_>>(),
        ["--", "/usr/bin/umount", "-i", target.to_str().unwrap()]
    );
    let script = command(None, target, UID, 1200, false);
    assert_eq!(
        script.get_args().collect::<Vec<_>>(),
        [
            "-n",
            "--",
            "/usr/bin/umount",
            "-i",
            target.to_str().unwrap()
        ]
    );
}
