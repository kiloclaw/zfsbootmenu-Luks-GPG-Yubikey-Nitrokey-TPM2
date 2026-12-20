use pretty_assertions::assert_eq;
use zbm_platform::{Input, Stream};
use zbm_testkit::FakeRunner;
use zbm_testkit::fakes::FakeFiles;

use super::*;

/// The mount point of the filesystem the tests chroot into.
const ROOT: &str = "/zfsbootmenu/environments/tank/ROOT/void/mnt";

/// `path` below [`ROOT`].
fn below(path: &str) -> std::path::PathBuf {
    Path::new(ROOT).join(path)
}

#[test]
fn each_special_mount_runs_mount_with_its_type_and_options() {
    let (runner, files) = (FakeRunner::new(), FakeFiles::new());
    let mount = Mount::new(&runner, &files);
    let tmp = mount.bind(Path::new("/tmp"), &below("tmp")).unwrap();
    let pids = pid_space();
    let proc = mount.proc(&below("proc"), Some(&pids)).unwrap();
    let sys = mount.sysfs(&below("sys")).unwrap();
    let read_only = mount.sysfs_read_only(&below("sys")).unwrap();
    let pts = mount.devpts(&below("dev/pts")).unwrap();
    let efivars = mount
        .efivarfs_in(&below("sys/firmware/efi/efivars"), "ro")
        .unwrap();
    let run = mount.tmpfs(&below("run")).unwrap();
    assert_eq!(tmp.path(), below("tmp"));
    for mounted in [tmp, proc, sys, read_only, pts, efivars, run] {
        let _ = mounted.leave();
    }
    assert_eq!(
        runner.lines(),
        [
            format!("mount -B /tmp {ROOT}/tmp"),
            format!("mount -t proc proc {ROOT}/proc"),
            format!("mount -t sysfs sys {ROOT}/sys"),
            format!("mount -t sysfs -o ro sys {ROOT}/sys"),
            format!("mount -t devpts pts {ROOT}/dev/pts"),
            format!("mount -t efivarfs efivarfs {ROOT}/sys/firmware/efi/efivars -o ro"),
            format!("mount -t tmpfs -o mode=0755,nosuid,nodev tmpfs {ROOT}/run"),
        ]
    );
    // Their messages show on the console, as the legacy script's did, and
    // only the `proc` is mounted in a process ID namespace.
    for call in runner.calls() {
        assert_eq!(call.get_stdout(), Stream::Inherit, "{}", call.display());
        assert_eq!(call.get_stderr(), Stream::Inherit, "{}", call.display());
        let space = call.program() == "mount" && call.get_args()[1] == "proc";
        assert_eq!(
            call.get_pid_namespace(),
            space.then_some(&pids),
            "{}",
            call.display()
        );
    }
}

/// A process ID namespace's token, which names none.
fn pid_space() -> PidSpace {
    let (reader, _writer) = std::io::pipe().unwrap();
    PidSpace::from(std::os::fd::OwnedFd::from(reader))
}

#[test]
fn a_failed_mount_returns_its_code_and_mounts_nothing() {
    let (runner, files) = (FakeRunner::new(), FakeFiles::new());
    runner.respond_program("mount", 32, "");
    let mount = Mount::new(&runner, &files);
    let target = below("dev");
    assert_eq!(mount.bind(Path::new("/dev"), &target).err(), Some(32));
    assert_eq!(mount.proc(&below("proc"), None).err(), Some(32));
    assert_eq!(mount.sysfs(&below("sys")).err(), Some(32));
    assert_eq!(mount.sysfs_read_only(&below("sys")).err(), Some(32));
    assert_eq!(mount.devpts(&below("dev/pts")).err(), Some(32));
    assert_eq!(mount.tmpfs(&below("run")).err(), Some(32));
    assert_eq!(
        mount
            .efivarfs_in(&below("sys/firmware/efi/efivars"), "rw")
            .err(),
        Some(32)
    );
    assert_eq!(HostEfivars::remount(mount, "rw").err(), Some(32));
    // Nothing was mounted, so nothing is unmounted, nor set back.
    let lines = runner.lines();
    assert_eq!(lines.len(), 8, "{lines:?}");
    assert!(
        lines.iter().all(|line| line.starts_with("mount ")),
        "{lines:?}"
    );
}

#[test]
fn guards_unmount_in_reverse() {
    let (runner, files) = (FakeRunner::new(), FakeFiles::new());
    let mount = Mount::new(&runner, &files);
    let mounting = {
        let _root = mount
            .zfs("tank/ROOT/void", Path::new(ROOT), true, Shown::Hidden)
            .unwrap();
        let _tmp = mount.bind(Path::new("/tmp"), &below("tmp")).unwrap();
        let _proc = mount.proc(&below("proc"), None).unwrap();
        let _sys = mount.sysfs(&below("sys")).unwrap();
        let _dev = mount.bind(Path::new("/dev"), &below("dev")).unwrap();
        let _host = HostEfivars::remount(mount, "rw").unwrap();
        let _efivars = mount
            .efivarfs_in(&below("sys/firmware/efi/efivars"), "rw")
            .unwrap();
        let _pts = mount.devpts(&below("dev/pts")).unwrap();
        runner.lines().len()
    };
    assert_eq!(
        runner.lines()[mounting..],
        [
            format!("umount {ROOT}/dev/pts"),
            format!("umount {ROOT}/sys/firmware/efi/efivars"),
            "mount -t efivarfs efivarfs /sys/firmware/efi/efivars -o remount,ro".to_owned(),
            format!("umount {ROOT}/dev"),
            format!("umount {ROOT}/sys"),
            format!("umount {ROOT}/proc"),
            format!("umount {ROOT}/tmp"),
            format!("umount {ROOT}"),
        ]
    );
}

#[test]
fn an_inner_guard_ignores_a_target_already_unmounted() {
    let (runner, files) = (FakeRunner::new(), FakeFiles::new());
    let mount = Mount::new(&runner, &files);
    let tmp = mount.bind(Path::new("/tmp"), &below("tmp")).unwrap();
    let proc = mount.proc(&below("proc"), None).unwrap();
    // The user unmounted /tmp in the chroot.
    runner.respond(&format!("umount {ROOT}/tmp"), 32, "");
    drop(proc);
    drop(tmp);
    assert_eq!(
        runner.lines()[2..],
        [format!("umount {ROOT}/proc"), format!("umount {ROOT}/tmp")]
    );
    // Quietly: `umount` says nothing on the console.
    for call in &runner.calls()[2..] {
        assert_eq!(*call.get_stdin(), Input::Null);
        assert_eq!(call.get_stdout(), Stream::Null);
        assert_eq!(call.get_stderr(), Stream::Null);
    }
}

#[test]
fn the_host_efivars_go_back_to_read_only_when_dropped() {
    let (runner, files) = (FakeRunner::new(), FakeFiles::new());
    let mount = Mount::new(&runner, &files);
    let host = HostEfivars::remount(mount, "rw").unwrap();
    assert_eq!(
        runner.lines(),
        ["mount -t efivarfs efivarfs /sys/firmware/efi/efivars -o remount,rw"]
    );
    drop(host);
    assert_eq!(
        runner.lines()[1],
        "mount -t efivarfs efivarfs /sys/firmware/efi/efivars -o remount,ro"
    );
    assert_eq!(runner.calls()[1].get_stdout(), Stream::Inherit);
}

/// The image's name servers, and where a chroot's are.
const RESOLV_CONF: &str = "/etc/resolv.conf";

#[test]
fn a_tmpfs_is_mounted_with_mode_0755_nosuid_and_nodev() {
    let (runner, files) = (FakeRunner::new(), FakeFiles::new());
    let mount = Mount::new(&runner, &files);
    drop(mount.tmpfs(&below("run")).unwrap());
    assert_eq!(
        runner.lines(),
        [
            format!("mount -t tmpfs -o mode=0755,nosuid,nodev tmpfs {ROOT}/run"),
            format!("umount {ROOT}/run"),
        ]
    );
    assert_eq!(runner.calls()[0].get_stdout(), Stream::Inherit);
    assert_eq!(runner.calls()[1].get_stdout(), Stream::Null);
}

#[test]
fn a_read_only_bind_is_bound_then_remounted_read_only() {
    let (runner, files) = (FakeRunner::new(), FakeFiles::new());
    let mount = Mount::new(&runner, &files);
    let target = below("etc/resolv.conf");
    let Ok(bound) = mount.bind_read_only(Path::new(RESOLV_CONF), &target) else {
        panic!("not bound: {:?}", runner.lines());
    };
    assert_eq!(bound.path(), target);
    // `remount,bind,ro`: without `bind`, the remount would make the file
    // system the file is on read-only, this system's own.
    assert_eq!(
        runner.lines(),
        [
            format!("mount -B /etc/resolv.conf {ROOT}/etc/resolv.conf"),
            format!("mount -o remount,bind,ro {ROOT}/etc/resolv.conf"),
        ]
    );
    for call in runner.calls() {
        assert_eq!(call.get_stdout(), Stream::Inherit, "{}", call.display());
    }
    drop(bound);
    assert_eq!(
        runner.lines()[2..],
        [format!("umount {ROOT}/etc/resolv.conf")]
    );
    assert_eq!(runner.calls()[2].get_stdout(), Stream::Null);
}

#[test]
fn a_bind_that_fails_runs_no_remount() {
    let (runner, files) = (FakeRunner::new(), FakeFiles::new());
    runner.respond_program("mount", 32, "");
    let mount = Mount::new(&runner, &files);
    let Err(error) = mount.bind_read_only(Path::new(RESOLV_CONF), &below("etc/resolv.conf")) else {
        panic!("bound: {:?}", runner.lines());
    };
    assert_eq!(error.code, 32);
    assert!(error.writable.is_none());
    assert_eq!(
        runner.lines(),
        [format!("mount -B /etc/resolv.conf {ROOT}/etc/resolv.conf")]
    );
}

#[test]
fn a_bind_whose_remount_fails_is_unmounted_and_its_code_returned() {
    let (runner, files) = (FakeRunner::new(), FakeFiles::new());
    let target = below("etc/resolv.conf");
    let remount = format!("mount -o remount,bind,ro {ROOT}/etc/resolv.conf");
    runner.respond(&remount, 32, "");
    let mount = Mount::new(&runner, &files);
    let Err(error) = mount.bind_read_only(Path::new(RESOLV_CONF), &target) else {
        panic!("bound: {:?}", runner.lines());
    };
    assert_eq!(error.code, 32);
    assert!(error.writable.is_none());
    drop(error);
    // Unmounted once, quietly, and not again when the error is dropped.
    assert_eq!(
        runner.lines()[1..],
        [remount, format!("umount {ROOT}/etc/resolv.conf")]
    );
    assert_eq!(runner.calls()[2].get_stdout(), Stream::Null);
}

#[test]
fn a_bind_that_can_be_neither_remounted_nor_unmounted_is_handed_back_writable() {
    let (runner, files) = (FakeRunner::new(), FakeFiles::new());
    let target = below("etc/resolv.conf");
    let unmount = format!("umount {ROOT}/etc/resolv.conf");
    runner.respond(
        &format!("mount -o remount,bind,ro {ROOT}/etc/resolv.conf"),
        32,
        "",
    );
    runner.respond(&unmount, 1, "");
    let mount = Mount::new(&runner, &files);
    let Err(error) = mount.bind_read_only(Path::new(RESOLV_CONF), &target) else {
        panic!("bound: {:?}", runner.lines());
    };
    assert_eq!(error.code, 32);
    let Some(writable) = error.writable else {
        panic!("the bind is hidden: {:?}", runner.lines());
    };
    assert_eq!(writable.path(), target);
    assert_eq!(runner.lines().len(), 3);
    // Dropping it tries again.
    drop(writable);
    assert_eq!(runner.lines()[3..], [unmount]);
}
