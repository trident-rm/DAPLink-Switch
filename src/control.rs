//! Local EP0 management. Never send a DAP packet to a radio peer.
use crate::{config, engine::Host, files::Port, platform::System};
use anyhow::{bail, ensure, Context, Result};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[cfg(unix)]
mod unix;
#[cfg(windows)]
use crate::windows::Channel;
#[cfg(unix)]
use unix::Channel;

pub(crate) const REQUEST: u8 = 0xd7;
pub(crate) const VALUE: u16 = 0x5344;
const VERSION: u8 = 2;
const RESTART: u8 = 1;
const HOT: u8 = 2;
const FAILED: u8 = 3;
const BUSY: u8 = 4;
pub(crate) type Packet = [u8; 16];

pub(crate) fn matches_firmware(port: &Port, vid: u16, pid: u16, version: u16) -> bool {
    vid == 0xfaed
        && format!("{pid:04x}") == port.usb.pid
        && version == u16::from_le_bytes([VERSION, 0x41])
}

fn status(reply: Packet) -> Result<Packet> {
    ensure!(
        reply[..5] == [0x9d, b'D', b'S', b'2', VERSION],
        "管理固件未就绪。"
    );
    Ok(reply)
}

fn command(cfg: &config::Config, token: u32) -> Result<Packet> {
    let mut packet = [0; 16];
    packet[..5].copy_from_slice(&[0x9d, b'D', b'S', b'1', VERSION]);
    packet[5] = RESTART;
    packet[6] = match cfg.mode.as_str() {
        "usb" => 1,
        "master" => 2,
        "slave" => 3,
        _ => bail!("未知模式。"),
    };
    packet[7] = match cfg.rate.as_str() {
        "2M" => 0x10,
        "1M" => 0,
        "500K" => 0x30,
        "125K" => 0x20,
        _ => bail!("无法核对运行速率。"),
    };
    let addr = u32::from_str_radix(&cfg.address, 16)?;
    ensure!(addr != 0 && token != 0, "不能激活零地址或空事务。");
    packet[8..12].copy_from_slice(&addr.to_le_bytes());
    packet[12..].copy_from_slice(&token.to_le_bytes());
    Ok(packet)
}

fn selected(ports: Vec<Port>, old: &Port) -> Result<Option<Port>> {
    let mut matches = ports.into_iter().filter(|p| p.usb == old.usb);
    let port = matches.next();
    ensure!(matches.next().is_none(), "探针身份不唯一。");
    Ok(port)
}

fn check(port: &Port, expected: &[u8]) -> Result<()> {
    ensure!(
        selected(System.scan()?, port)?.as_ref() == Some(port),
        "USB 连接或挂载盘已变化。"
    );
    port.verify_marker()?;
    ensure!(port.bytes()? == expected, "探针配置文件已变化。");
    Ok(())
}

// A remount alone must never count as a reboot. Linux block paths and macOS
// BSD names may change, even though the probe is on the same physical port.
fn reconnected(old: &Port, new: &Port) -> bool {
    if cfg!(windows) && (new.identity != old.identity || new.arrival <= old.arrival) {
        return false;
    }
    if cfg!(target_os = "macos") && new.arrival == old.arrival {
        return false;
    }
    // Linux can recycle a mount ID immediately after unmounting.
    old.usb == new.usb
        && !new.readonly
        && old.connection.is_some()
        && new.connection.is_some()
        && old.connection != new.connection
}

#[cfg(target_os = "linux")]
pub(crate) enum Restart {
    Unmount,
    Poll,
}

fn restarted(
    old: &Port,
    expected: &[u8],
    sent: &Packet,
    #[cfg(target_os = "linux")] restart: &mut dyn FnMut(Restart) -> Result<()>,
) -> Result<String> {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(12) {
        // A failed hot switch can arm an immediate firmware reset. Give
        // the Linux session a chance to release its old mount right away.
        #[cfg(target_os = "linux")]
        restart(Restart::Poll)?;
        std::thread::sleep(Duration::from_millis(200));
        let Some(port) = selected(System.scan()?, old)? else {
            continue;
        };
        if !reconnected(old, &port) {
            continue;
        }
        let Ok(Some(channel)) = Channel::open(&port) else {
            continue;
        };
        let Ok(status) = channel.read().and_then(status) else {
            continue;
        };
        if status[5] != 0 || status[12..] != [0; 4] {
            continue;
        }
        ensure!(status[6..12] == sent[6..12], "重启后运行配置不匹配。");
        check(&port, expected)?;
        return Ok("主机已重启，运行配置一致。请核对无线目标。".into());
    }
    bail!("等待重启及运行配置超时，请检查 USB 连接和配置盘挂载。")
}

fn choose_action(before: &Packet, previous: &config::Config, goal: &Packet) -> u8 {
    // Check the actual running config as well as the file preview. A pending
    // mode/rate change or stale file must take the full boot path.
    if matches!(before[5], 0 | HOT)
        && previous.mode == "master"
        && before[6] == 2
        && before[6..8] == goal[6..8]
        && before[8..12] != goal[8..12]
        && command(previous, 1).is_ok_and(|p| p[6..12] == before[6..12])
    {
        HOT
    } else {
        RESTART
    }
}

fn confirmed(reply: &Packet, sent: &Packet) -> bool {
    reply[5] == HOT && reply[6..] == sent[6..]
}

// The submission closure is consumed even on a lost acknowledgement. Only
// status reads can be repeated, including when the MCU arms its own reset.
fn exchange(
    previous: &config::Config,
    goal: &config::Config,
    token: u32,
    mut read: impl FnMut() -> Result<Packet>,
    submit: impl FnOnce(&Packet) -> Result<()>,
) -> Result<Packet> {
    let before = status(read().context("读取主机状态失败。")?)?;
    ensure!(
        matches!(before[5], 0 | HOT | FAILED),
        "主机正在处理其他操作。"
    );
    let mut packet = command(goal, token)?;
    packet[5] = choose_action(&before, previous, &packet);
    submit(&packet)?;
    if packet[5] == RESTART {
        return Ok(packet);
    }
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(3) {
        std::thread::sleep(Duration::from_millis(25));
        let reply = status(read()?)?;
        if reply[5] == BUSY || reply[12..] != packet[12..] {
            continue;
        }
        if reply[5] == RESTART {
            packet[5] = RESTART;
        } else {
            ensure!(confirmed(&reply, &packet), "热切换失败或运行地址不匹配。");
        }
        return Ok(packet);
    }
    bail!("热切换未收到匹配的事务回执。")
}

pub(crate) fn activate(
    port: &Port,
    previous: &config::Config,
    expected: &[u8],
    #[cfg(target_os = "linux")] restart: &mut dyn FnMut(Restart) -> Result<()>,
) -> Result<Option<String>> {
    // Stock probes keep the manual workflow. No vendor request is sent until
    // the device descriptor identifies this exact firmware release.
    ensure!(port.connection.is_some(), "无法确认本次 USB 连接。");
    let Some(channel) = Channel::open(port)? else {
        return Ok(None);
    };
    let token = (SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos() as u32).max(1);
    let sent = exchange(
        previous,
        &config::parse(expected)?,
        token,
        || channel.read(),
        |packet| {
            check(port, expected)?;
            #[cfg(target_os = "macos")]
            if packet[5] == RESTART {
                crate::platform::unmount_for_restart(port)?;
            }
            #[cfg(target_os = "linux")]
            if packet[5] == HOT {
                crate::linux::sync_volume(port)?;
            } else {
                restart(Restart::Unmount)?;
            }
            channel.send(packet).context("发送生效请求失败。")
        },
    )?;
    if sent[5] == HOT {
        check(port, expected)?;
        return Ok(Some("主机已热切换，运行地址一致。请核对无线目标。".into()));
    }
    drop(channel);
    restarted(
        port,
        expected,
        &sent,
        #[cfg(target_os = "linux")]
        restart,
    )
    .map(Some)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn probe() -> Port {
        Port {
            usb: crate::usb::Usb::probe("FAED", "4874", "0000DEAD", "1-1").unwrap(),
            connection: Some("first".into()),
            arrival: 20,
            ..Default::default()
        }
    }

    #[test]
    fn descriptor_must_match_the_selected_probe_and_release() {
        let port = probe();
        assert!(matches_firmware(&port, 0xfaed, 0x4874, 0x4102));
        assert!(!matches_firmware(&port, 0xfaed, 0x4874, 0x0100));
        assert!(!matches_firmware(&port, 0xfaed, 0x4874, 0x4101));
        assert!(!matches_firmware(&port, 0xfaed, 0x4873, 0x4102));
        assert!(!matches_firmware(&port, 0xabcd, 0x4874, 0x4102));
    }

    #[test]
    fn reboot_needs_a_new_connection_on_the_same_unique_usb_port() {
        let old = probe();
        let mut other = old.clone();
        other.usb.bus_id = "1-2".into();
        assert_eq!(selected(vec![other.clone()], &old).unwrap(), None);
        assert!(selected(vec![old.clone(), old.clone()], &old).is_err());
        let mut new = old.clone();
        new.arrival += 1;
        assert!(!reconnected(&old, &new));
        new.connection = None;
        assert!(!reconnected(&old, &new));
        new.connection = Some("second".into());
        assert!(reconnected(&old, &new));
        assert!(!reconnected(&other, &new));
        new.arrival = old.arrival;
        assert_eq!(reconnected(&old, &new), cfg!(target_os = "linux"));
        new.arrival += 1;
        new.identity = "renumbered disk".into();
        assert_eq!(reconnected(&old, &new), cfg!(unix));
        new.readonly = true;
        assert!(!reconnected(&old, &new));
    }

    #[test]
    fn hot_exchange_ignores_stale_replies_and_never_resubmits() -> Result<()> {
        let old = config::parse(b"[base]\nmode=master\naddr=11223344\n[advance]\nrate=2M\n")?;
        let mut goal = config::parse(b"[base]\nmode=master\naddr=12345678\n[advance]\nrate=2M\n")?;
        let mut before = command(&old, 5)?;
        before[3] = b'2';
        before[5] = HOT;
        let mut sent = command(&goal, 6)?;
        sent[5] = HOT;
        for op in [HOT, RESTART, FAILED] {
            let mut reply = sent;
            reply[3] = b'2';
            reply[5] = op;
            let mut busy = reply;
            busy[5] = BUSY;
            let mut responses = [before, before, busy, reply].into_iter();
            let result = exchange(
                &old,
                &goal,
                6,
                || Ok(responses.next().unwrap()),
                |packet| {
                    assert_eq!(packet, &sent);
                    Ok(())
                },
            );
            assert_eq!(responses.len(), 0);
            if op == FAILED {
                assert!(result.is_err());
            } else {
                assert_eq!(result?[5], op);
            }
        }
        for index in 0..=5 {
            let mut invalid = before;
            invalid[index] ^= 0x80;
            assert!(
                exchange(&old, &goal, 6, || Ok(invalid), |_| panic!("invalid status")).is_err()
            );
        }
        goal.rate = "500K".into();
        let mut once = std::iter::once(before);
        let result = exchange(
            &old,
            &goal,
            6,
            || Ok(once.next().unwrap()),
            |packet| {
                assert_eq!(packet[5], RESTART);
                Ok(())
            },
        )?;
        assert_eq!(result[5], RESTART);
        Ok(())
    }

    #[test]
    fn only_hot_switch_a_matching_running_master() {
        let cfg =
            config::parse(b"[base]\nmode=master\naddr=11223344\n[advance]\nrate=500K\n").unwrap();
        let mut before = command(&cfg, 15).unwrap();
        before[5] = 0;
        let mut goal = command(&cfg, 16).unwrap();
        assert_eq!(choose_action(&before, &cfg, &goal), RESTART);
        goal[8] ^= 1;
        assert_eq!(choose_action(&before, &cfg, &goal), HOT);
        for index in [6, 7, 8] {
            let mut stale = before;
            stale[index] ^= 1;
            assert_eq!(choose_action(&stale, &cfg, &goal), RESTART);
        }
        for index in [6, 7] {
            let mut changed = goal;
            changed[index] ^= 1;
            assert_eq!(choose_action(&before, &cfg, &changed), RESTART);
        }
        before[5] = FAILED;
        assert_eq!(choose_action(&before, &cfg, &goal), RESTART);
        goal[5] = HOT;
        let mut reply = goal;
        reply[3] = b'2';
        assert!(confirmed(&reply, &goal));
        for index in 5..16 {
            let mut wrong = reply;
            wrong[index] ^= 1;
            assert!(!confirmed(&wrong, &goal));
        }
    }

    #[test]
    fn management_frame_matches_firmware() {
        let mut cfg =
            config::parse(b"[base]\nmode=master\naddr=12345678\n[advance]\nrate=500K\n").unwrap();
        assert_eq!(
            command(&cfg, 1).unwrap(),
            [0x9d, 68, 83, 49, VERSION, 1, 2, 0x30, 0x78, 0x56, 0x34, 0x12, 1, 0, 0, 0]
        );
        cfg.address = "00000000".into();
        assert!(command(&cfg, 1).is_err());
    }
}
