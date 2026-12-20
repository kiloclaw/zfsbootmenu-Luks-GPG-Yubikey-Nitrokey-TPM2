//! The namespaces of a chroot (ROADMAP.md SB18), in
//! `runtime-rust-recovery`, seen from the chroot and from the image around
//! it. The test environment's shell has no program but busybox, which runs
//! each one.
//!
//! - after the menu's chroot and its exit, in the recovery shell, every
//!   thread of ZFSBootMenu's processes is in the mount namespace of the
//!   image's `/proc/1` ([`after_the_menu_s_chroot`]). The menu still
//!   serves what comes after: the recovery shell itself, `zsnapshots`'s
//!   menu and `zkexec`'s boot;
//! - the recovery shell's `zfs-chroot tplain/ROOT/be`, read-only after
//!   Enter at the question ([`read_only`]): its process 1 is ZFSBootMenu's
//!   `chroot-init`, which `kill -9 1` leaves running; process 1's root is
//!   not the shell's, as `ischroot` needs, and its `..` leads nowhere; the
//!   bounding set is the image's without the capabilities that reach past
//!   the chroot's files ([`Q2`]), so a `tmpfs` does not mount; its `sysfs`
//!   and `/proc/sys` are read-only, so the kernel's `core_pattern` cannot
//!   be written; and `zfs list` still works. A `sleep` the shell leaves
//!   behind, in a session of its own, is gone once `zfs-chroot` ended,
//!   without the warning of a process 1 that does not end;
//! - last, its `zfs-chroot tplain/ROOT/be`, read/write after Escape at the
//!   question, which imports `tplain` read/write, with the image's `/dev`
//!   shared meanwhile ([`read_write`]): the chroot's `mountinfo` shows no
//!   mount shared with another namespace or receiving from one, and its
//!   bounding set is the image's; the shell mounts a `tmpfs` on `/dev/x`,
//!   below the image's `/dev` it binds, and one on `/root`, and leaves
//!   both. After it, the image has no mount on `/dev/x`, its mounts are
//!   those before the chroot by mount ID and mount point, its `/dev/pts`
//!   among them, and the environment is not mounted; the directory
//!   `/dev/x` stays. Then the image's `/dev` is private again, unless it
//!   was shared before the step, whatever the checks found.

use super::links::{after_prompt, has_answer};
use super::{CHROOT_QUESTION, SHELL_CHROOT};
use crate::error::Result;
use crate::record::Test;
use crate::vm::{Sh, Vm};

/// The environment the chroots open.
const ROOT: &str = "tplain/ROOT/be";

/// The chroot shell's prompt in [`ROOT`], once the notices are said.
const ROOT_PROMPT: &str = "screen:tplain/ROOT/be / > ";

/// `zfs-chroot`'s exit status, its first group, once its line ended: the
/// recovery shell is back. Its command line, which names `$?`, does not
/// match.
const CHROOT_EXITED: &str = r"ZFS-CHROOT-RC=([0-9]+)\r*\n";

/// What prints, in the recovery shell, how many threads ZFSBootMenu's
/// processes have, those whose program is `zbm`, and how many of them are
/// in a mount namespace other than the image's `/proc/1`'s. A thread whose
/// namespace cannot be read, because it or its process ended meanwhile, is
/// not counted.
const ZBM_THREADS: &str = "r=$(readlink /proc/1/ns/mnt); n=0; o=0; for p in /proc/[0-9]*; do \
     e=$(readlink $p/exe) && [ \"${e##*/}\" = zbm ] || continue; for t in $p/task/*; do \
     m=$(readlink $t/ns/mnt) || continue; n=$((n + 1)); [ \"$m\" = \"$r\" ] || o=$((o + 1)); \
     done; done; echo \"ZBM-THREADS=$n ELSEWHERE=$o\"";

/// The image's bounding set, as the recovery shell's programs have it.
const IMAGE_BOUND: &str = "grep CapBnd /proc/self/status";

/// The bounding set of the chroot shell's programs.
const CHROOT_BOUND: &str = "busybox grep CapBnd /proc/self/status";

/// The capabilities a read-only chroot gives up (the maintainer's answer
/// Q2 to SB18), by their bits: `DAC_READ_SEARCH` (2), `SYS_MODULE` (16),
/// `SYS_RAWIO` (17), `SYS_CHROOT` (18), `SYS_PTRACE` (19), `SYS_ADMIN`
/// (21), `SYS_BOOT` (22), `PERFMON` (38) and `BPF` (39).
const Q2: u64 = (1 << 2)
    | (1 << 16)
    | (1 << 17)
    | (1 << 18)
    | (1 << 19)
    | (1 << 21)
    | (1 << 22)
    | (1 << 38)
    | (1 << 39);

/// What prints the arguments of the chroot's process 1, separated by
/// spaces.
const INIT_CMDLINE: &str = r"busybox tr '\0' ' ' < /proc/1/cmdline";

/// What sends `SIGKILL` to the chroot's process 1, then prints its
/// arguments as [`INIT_CMDLINE`] does.
const KILL_INIT: &str = r"busybox kill -9 1; busybox tr '\0' ' ' < /proc/1/cmdline";

/// How long [`KILL_INIT`] may take, in seconds: a process 1 it killed ends
/// the chroot and its shell, and the recovery shell's `ZFS-CHROOT-RC=`
/// ends the command instead.
const KILL_PATIENCE: u64 = 60;

/// What prints the device and inode of process 1's root and of the
/// shell's, each on its line.
const ROOTS: &str = "busybox stat -c %d:%i /proc/1/root/ /";

/// What lists the names of the parent of process 1's root, one a line.
const INIT_ROOT_UP: &str = "busybox ls -1a /proc/1/root/..";

/// What mounts a `tmpfs` on the environment's `/root`, which it has.
const MOUNT_ROOT: &str = "busybox mount -t tmpfs y /root";

/// What writes the kernel's `core_pattern` with its own value, which
/// changes nothing where the write succeeds.
const CORE_PATTERN: &str =
    "busybox cat /proc/sys/kernel/core_pattern > /proc/sys/kernel/core_pattern";

/// What prints the mount point and options of the chroot's `sysfs` and of
/// its `/proc/sys`.
const KERNEL_RO: &str =
    r#"busybox awk '$5 == "/sys" || $5 == "/proc/sys" {print $5, $6}' /proc/self/mountinfo"#;

/// The environment's `zfs`, which lists [`ROOT`].
const ZFS_LIST: &str = "/usr/sbin/zfs list -H -o name tplain/ROOT/be";

/// The exit status of a shell that finds no such program.
const NOT_FOUND: i32 = 127;

/// The program the chroot's shell leaves behind, by its arguments.
const SLEEP: &str = "busybox sleep 4711";

/// What leaves [`SLEEP`] behind in a session of its own, then counts it
/// among the processes of the chroot.
const LEAVE_SLEEP: &str = "busybox setsid busybox sleep 4711 & busybox sleep 1; \
     busybox ps -o args | busybox grep -cx 'busybox sleep 4711'";

/// What counts [`SLEEP`] among the image's processes.
const LEFT_BEHIND: &str = "ps -e -o args | grep -cx 'busybox sleep 4711'";

/// What counts the warnings of a chroot's process 1 that does not end in
/// the kernel's log.
const STUCK: &str = "dmesg | grep -c 'a process of the chroot does not end'";

/// What succeeds when the image's `/dev` is shared already: one of its
/// optional fields, from the seventh field to `-`, is a `shared:` mark.
const DEV_SHARED: &str = "awk '$5 == \"/dev\" {for (i = 7; i <= NF && $i != \"-\"; i++) \
     if ($i ~ /^shared:/) s = 1} END {exit !s}' /proc/self/mountinfo";

/// What makes the image's `/dev` shared, so that a mount below it would
/// reach every namespace that has a copy of it.
const SHARE: &str = "mount --make-shared /dev";

/// What makes the image's `/dev` private again.
const UNSHARE: &str = "mount --make-private /dev";

/// How long [`UNSHARE`] may take, in seconds: it also runs after a step
/// failed, on a console that may not answer.
const UNSHARE_PATIENCE: u64 = 60;

/// What saves the image's mounts, by mount ID and mount point, to
/// `/tmp/zbmtest-mounts`.
pub(super) const SAVE_MOUNTS: &str =
    "awk '{print $1, $5}' /proc/self/mountinfo > /tmp/zbmtest-mounts";

/// What succeeds when the image's mounts are those [`SAVE_MOUNTS`] saved,
/// by mount ID and mount point, and prints each that is new or gone.
pub(super) const SAME_MOUNTS: &str = "awk 'FILENAME == ARGV[1] {seen[$0] = 1; next} \
     {line = $1 \" \" $5; if (line in seen) delete seen[line]; else {print \"new: \" line; n++}} \
     END {for (line in seen) {print \"gone: \" line; n++}; exit (n > 0)}' \
     /tmp/zbmtest-mounts /proc/self/mountinfo";

/// What counts the marks of mounts shared with another namespace or
/// receiving from one in the chroot's raw `mountinfo`, among each mount's
/// optional fields, from the seventh field to `-`.
const PROPAGATION: &str = "busybox awk '{for (i = 7; i <= NF && $i != \"-\"; i++) \
     if ($i ~ /^(shared|master|propagate_from):/) n++} END {print n + 0}' /proc/self/mountinfo";

/// What mounts a `tmpfs` on `/dev/x` in the chroot, then counts the mounts
/// there.
const MOUNT_DEV_X: &str = "busybox mkdir -p /dev/x && busybox mount -t tmpfs x /dev/x && \
     busybox grep -cE '^([^ ]+ ){4}/dev/x ' /proc/self/mountinfo";

/// What counts the image's mounts on `/dev/x`.
const ON_DEV_X: &str = "grep -cE '^([^ ]+ ){4}/dev/x ' /proc/self/mountinfo";

/// What prints whether ZFS has [`ROOT`] mounted in the image.
const ROOT_MOUNTED: &str = "zfs get -H -o value mounted tplain/ROOT/be";

/// A mode of the chroot, and the key at the question that chooses it.
struct Mode {
    /// The mode, as the chroot's notice names it.
    name: &'static str,
    /// The key.
    key: &'static str,
    /// The key's name.
    key_name: &'static str,
}

/// A read-only chroot, Enter at the question.
const READ_ONLY: Mode = Mode {
    name: "read-only",
    key: "\r",
    key_name: "Enter",
};

/// A read/write chroot, Escape at the question.
const READ_WRITE: Mode = Mode {
    name: "read/write",
    key: "\x1b",
    key_name: "Escape",
};

/// After the menu's chroot, in the recovery shell the menu opened: every
/// thread of ZFSBootMenu's processes is in the image's mount namespace.
///
/// # Errors
///
/// When the command does not end in time.
pub(super) fn after_the_menu_s_chroot(test: &Test, vm: &mut Vm<'_>) -> Result<()> {
    test.step("after the menu's chroot: the mount namespace of each thread of ZFSBootMenu");
    let (code, said) = vm.sh_show(ZBM_THREADS)?;
    let threads = threads(&said);
    let shown = threads.map_or_else(
        || "none counted".to_owned(),
        |(all, elsewhere)| format!("{all} threads, {elsewhere} elsewhere"),
    );
    test.check(
        code == 0 && threads.is_some_and(|(all, elsewhere)| all > 0 && elsewhere == 0),
        &format!(
            "after the menu's chroot, every thread of ZFSBootMenu is in the image's mount \
             namespace ({shown})"
        ),
    );
    Ok(())
}

/// The recovery shell's read-only chroot of [`ROOT`]: its process ID
/// namespace and its capabilities, then what is left once it ended.
///
/// # Errors
///
/// When a step cannot be done, or `zfs-chroot` does not end.
pub(super) fn read_only(test: &Test, vm: &mut Vm<'_>) -> Result<()> {
    test.step("zfs-chroot tplain/ROOT/be, read-only: its process 1 and its capabilities");
    let (_, said) = vm.sh_show(IMAGE_BOUND)?;
    let image = bounding_set(&said);
    if !open(test, vm, &READ_ONLY)? || !pid_namespace(test, vm)? {
        return Ok(());
    }
    capabilities(test, vm, image)?;
    test.step("the shell leaves a sleep behind, in a session of its own");
    let (code, said) = vm.sh_show(LEAVE_SLEEP)?;
    test.check(
        code == 0 && has_answer(&said, "1"),
        &format!("in the chroot, {SLEEP} runs in a session of its own ({code})"),
    );
    leave(test, vm, &READ_ONLY)?;
    let (code, said) = vm.sh_show(LEFT_BEHIND)?;
    test.check(
        code == 1 && has_answer(&said, "0"),
        &format!("after the chroot, the image runs no {SLEEP} ({code})"),
    );
    let (code, said) = vm.sh_show(STUCK)?;
    test.check(
        code == 1 && has_answer(&said, "0"),
        &format!(
            "no chroot's process 1 was left running: the kernel's log has no warning ({code})"
        ),
    );
    Ok(())
}

/// Sends [`SHELL_CHROOT`] and answers its question with `mode`'s key;
/// whether the chroot's shell opened, with the notice of `mode`. When it
/// did not, `zfs-chroot` has ended.
///
/// # Errors
///
/// When a key cannot be sent, or neither the question, the shell nor the
/// end of `zfs-chroot` shows.
fn open(test: &Test, vm: &mut Vm<'_>, mode: &Mode) -> Result<bool> {
    vm.sendline(SHELL_CHROOT)?;
    let asked = vm.expect(&[CHROOT_QUESTION, CHROOT_EXITED], 120)? == 0;
    if asked {
        test.step(&format!("{}: the chroot, {}", mode.key_name, mode.name));
        vm.send(mode.key)?;
    }
    let opened = asked && vm.expect(&[ROOT_PROMPT, CHROOT_EXITED], 300)? == 0;
    let notice = format!("{ROOT} is mounted {}", mode.name);
    test.check(
        opened && vm.console().screen().contains(&notice),
        &format!(
            "{} at zfs-chroot's question opens a {} chroot of {ROOT}",
            mode.key_name, mode.name
        ),
    );
    Ok(opened)
}

/// In the chroot's shell: its process 1, which `kill -9 1` leaves running,
/// and that process's root. Whether the chroot's shell still runs.
///
/// # Errors
///
/// When a command does not end in time.
fn pid_namespace(test: &Test, vm: &mut Vm<'_>) -> Result<bool> {
    let (code, said) = vm.sh_show(INIT_CMDLINE)?;
    test.check(
        code == 0 && is_chroot_init(&said),
        &format!("in the chroot, process 1 is ZFSBootMenu's chroot-init ({code})"),
    );
    let (code, said) = vm.sh_with(KILL_INIT, Sh::default().show().timeout(KILL_PATIENCE))?;
    // The recovery shell's status ended the command: the chroot ended.
    let ended = said.contains("ZFS-CHROOT-");
    test.check(
        !ended && is_chroot_init(&said),
        &format!("in the chroot, kill -9 1 leaves process 1 running ({code})"),
    );
    if ended {
        return Ok(false);
    }
    let (code, said) = vm.sh_show(ROOTS)?;
    test.check(
        code == 0 && has_two_roots(&said),
        &format!("in the chroot, process 1's root is not the shell's, as ischroot needs ({code})"),
    );
    let (code, said) = vm.sh_show(INIT_ROOT_UP)?;
    test.check(
        code == 0 && answers(&said) == [".", ".."],
        &format!("in the chroot, process 1's root is empty and has no parent ({code})"),
    );
    Ok(true)
}

/// In the read-only chroot's shell: the bounding set, compared with the
/// image's, `image`; a mount, which fails without `SYS_ADMIN`; a write of
/// the kernel's settings, which root may make but the read-only
/// `/proc/sys` refuses; the read-only `sysfs` and `/proc/sys`; and
/// `zfs list`, which the environment may not have.
///
/// # Errors
///
/// When a command does not end in time.
fn capabilities(test: &Test, vm: &mut Vm<'_>, image: Option<u64>) -> Result<()> {
    let (_, said) = vm.sh_show(CHROOT_BOUND)?;
    let bound = bounding_set(&said);
    test.check(
        image.is_some() && bound == image.map(|image| image & !Q2),
        &format!(
            "in the read-only chroot, the bounding set is the image's without Q2's capabilities \
             ({} of {})",
            hex(bound),
            hex(image)
        ),
    );
    let (code, _) = vm.sh_show(MOUNT_ROOT)?;
    test.check(
        code != 0,
        &format!("in the read-only chroot, a tmpfs does not mount ({code})"),
    );
    let (code, _) = vm.sh_show(CORE_PATTERN)?;
    test.check(
        code != 0,
        &format!("in the read-only chroot, the kernel's core_pattern cannot be written ({code})"),
    );
    let (code, said) = vm.sh_show(KERNEL_RO)?;
    test.check(
        code == 0 && is_read_only(&said, "/sys"),
        &format!("in the read-only chroot, sysfs is mounted read-only ({code})"),
    );
    test.check(
        code == 0 && is_read_only(&said, "/proc/sys"),
        &format!("in the read-only chroot, /proc/sys is read-only ({code})"),
    );
    let (code, said) = vm.sh_show(ZFS_LIST)?;
    if code == NOT_FOUND {
        test.step("the environment has no zfs: zfs list is not tried");
    } else {
        test.check(
            code == 0 && has_answer(&said, ROOT),
            &format!("in the read-only chroot, zfs list lists {ROOT} ({code})"),
        );
    }
    Ok(())
}

/// `exit` in the chroot's shell, after which `zfs-chroot` must end with 0.
///
/// # Errors
///
/// When `zfs-chroot` does not end: the steps after it would run in the
/// chroot.
fn leave(test: &Test, vm: &mut Vm<'_>, mode: &Mode) -> Result<()> {
    test.step("exit: back to the recovery shell");
    vm.sendline("exit")?;
    let ended = vm.expect1(CHROOT_EXITED, 120);
    let status = if ended.is_ok() {
        vm.group(1)
    } else {
        "none".to_owned()
    };
    test.check(
        status == "0",
        &format!(
            "zfs-chroot ends with 0 once the {} chroot's shell ended ({status})",
            mode.name
        ),
    );
    ended
}

/// The recovery shell's read/write chroot of [`ROOT`], with the image's
/// `/dev` shared meanwhile, unless it is shared already: the chroot's
/// mounts reach no other namespace and receive none. The image's `/dev` is
/// private again afterwards, whatever the checks found. After a step that
/// could not be done, the command is sent all the same, and it reaches the
/// image only when the recovery shell is back.
///
/// # Errors
///
/// When a step cannot be done, or `zfs-chroot` does not end.
pub(super) fn read_write(test: &Test, vm: &mut Vm<'_>) -> Result<()> {
    test.step("zfs-chroot tplain/ROOT/be, read/write, with the image's /dev shared");
    let (code, _) = vm.sh_show(DEV_SHARED)?;
    let shared = code == 0;
    if shared {
        test.step("the image's /dev is shared already");
    } else {
        vm.must(SHARE)?;
    }
    let checked = isolated(test, vm);
    if shared {
        return checked;
    }
    let undone = vm.sh_with(UNSHARE, Sh::default().timeout(UNSHARE_PATIENCE));
    checked?;
    let (code, _) = undone?;
    test.check(
        code == 0,
        &format!("the image's /dev is private again, as it was ({code})"),
    );
    Ok(())
}

/// The read/write chroot of [`ROOT`]: the image's mounts saved, the
/// chroot's propagation, bounding set and mounts, then the image's mounts
/// once it ended.
///
/// # Errors
///
/// When a step cannot be done, or `zfs-chroot` does not end.
fn isolated(test: &Test, vm: &mut Vm<'_>) -> Result<()> {
    vm.must(SAVE_MOUNTS)?;
    let (_, said) = vm.sh_show(IMAGE_BOUND)?;
    let image = bounding_set(&said);
    if !open(test, vm, &READ_WRITE)? {
        return Ok(());
    }
    let (code, said) = vm.sh_show(PROPAGATION)?;
    test.check(
        code == 0 && has_answer(&said, "0"),
        &format!(
            "in the chroot, no mount is shared with another namespace or receives from one \
                  ({code})"
        ),
    );
    let (_, said) = vm.sh_show(CHROOT_BOUND)?;
    let bound = bounding_set(&said);
    test.check(
        image.is_some() && bound == image,
        &format!(
            "in the read/write chroot, the bounding set is the image's ({} of {})",
            hex(bound),
            hex(image)
        ),
    );
    test.step("the shell mounts a tmpfs on /dev/x and one on /root, and leaves them");
    let (code, said) = vm.sh_show(MOUNT_DEV_X)?;
    test.check(
        code == 0 && has_answer(&said, "1"),
        &format!("in the chroot, a tmpfs mounts on /dev/x, below the bound /dev ({code})"),
    );
    let (code, _) = vm.sh_show(MOUNT_ROOT)?;
    test.check(
        code == 0,
        &format!("in the read/write chroot, a tmpfs mounts on /root ({code})"),
    );
    leave(test, vm, &READ_WRITE)?;
    after_the_read_write_chroot(test, vm)
}

/// In the recovery shell, after the read/write chroot: nothing it mounted
/// reached the image, whose mounts are those before it, and the
/// environment is not mounted.
///
/// # Errors
///
/// When a command does not end in time.
fn after_the_read_write_chroot(test: &Test, vm: &mut Vm<'_>) -> Result<()> {
    let (code, said) = vm.sh_show(ON_DEV_X)?;
    test.check(
        code == 1 && has_answer(&said, "0"),
        &format!("after the chroot, the image's shared /dev has no mount on /dev/x ({code})"),
    );
    let (code, _) = vm.sh_show(SAME_MOUNTS)?;
    test.check(
        code == 0,
        &format!(
            "after the chroot, the image's mounts are those before it, its /dev/pts among them \
             ({code})"
        ),
    );
    let (code, said) = vm.sh_show(ROOT_MOUNTED)?;
    test.check(
        code == 0 && has_answer(&said, "no"),
        &format!("after the chroot, ZFS has {ROOT} not mounted ({code})"),
    );
    Ok(())
}

/// The counts [`ZBM_THREADS`] prints: all the threads, then those in
/// another mount namespace.
fn threads(said: &str) -> Option<(u32, u32)> {
    said.lines().find_map(|line| {
        let rest = line.trim().strip_prefix("ZBM-THREADS=")?;
        let (all, elsewhere) = rest.split_once(" ELSEWHERE=")?;
        Some((all.parse().ok()?, elsewhere.parse().ok()?))
    })
}

/// The bounding set that a line of `said` shows after `CapBnd:`.
fn bounding_set(said: &str) -> Option<u64> {
    said.lines().find_map(|line| {
        let (_, after) = line.split_once("CapBnd:")?;
        u64::from_str_radix(after.trim(), 16).ok()
    })
}

/// `set` in hexadecimal, or `none`.
fn hex(set: Option<u64>) -> String {
    set.map_or_else(|| "none".to_owned(), |set| format!("{set:016x}"))
}

/// Whether a line of `said`, the prompt left out, is what [`INIT_CMDLINE`]
/// prints for ZFSBootMenu's `chroot-init`: a program, then `chroot-init`.
fn is_chroot_init(said: &str) -> bool {
    said.lines()
        .any(|line| after_prompt(line).split_whitespace().nth(1) == Some("chroot-init"))
}

/// Whether `said` holds two devices and inodes, as [`ROOTS`] prints them,
/// that differ.
fn has_two_roots(said: &str) -> bool {
    let roots: Vec<&str> = answers(said)
        .into_iter()
        .filter(|answer| {
            answer.split_once(':').is_some_and(|(device, inode)| {
                [device, inode]
                    .iter()
                    .all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
            })
        })
        .collect();
    matches!(roots.as_slice(), [init, shell] if init != shell)
}

/// Whether `said`, as [`KERNEL_RO`] prints it, shows `path` mounted with
/// `ro` first among its options.
fn is_read_only(said: &str, path: &str) -> bool {
    answers(said).iter().any(|answer| {
        let mut words = answer.split_whitespace();
        words.next() == Some(path)
            && words
                .next()
                .is_some_and(|options| options.split(',').next() == Some("ro"))
    })
}

/// The lines of `said`, each without the chroot shell's prompt, trimmed,
/// those left empty left out.
fn answers(said: &str) -> Vec<&str> {
    said.lines()
        .map(|line| after_prompt(line).trim())
        .filter(|line| !line.is_empty())
        .collect()
}

#[cfg(test)]
pub(super) mod tests;
