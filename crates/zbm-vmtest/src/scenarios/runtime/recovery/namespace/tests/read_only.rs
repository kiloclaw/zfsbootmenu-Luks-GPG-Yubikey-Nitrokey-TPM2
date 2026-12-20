//! The recovery shell's read-only chroot: its process 1 and its
//! capabilities.

use pretty_assertions::assert_eq;

use super::*;
/// What the shells answer in and after the read-only chroot.
#[derive(Clone, Copy)]
struct ReadOnly {
    /// The notices of the chroot, after Enter at the question.
    notices: &'static str,
    /// The arguments of process 1.
    init: &'static str,
    /// The same after `kill -9 1`.
    killed: &'static str,
    /// The two roots.
    roots: &'static str,
    /// The names in the parent of process 1's root.
    up: &'static str,
    /// The chroot's bounding set.
    bound: &'static str,
    /// A mount on `/root`.
    mount: &'static str,
    /// A write of `core_pattern`.
    core: &'static str,
    /// The `sysfs` and `/proc/sys` with their options.
    kernel: &'static str,
    /// `zfs list`.
    zfs: &'static str,
    /// The sleep left behind, counted.
    sleep: &'static str,
    /// The sleep counted in the image.
    left: &'static str,
    /// The warnings of a process 1 that does not end, counted.
    stuck: &'static str,
}

/// The answers of a read-only chroot as SB18 makes it.
const CONFINED: ReadOnly = ReadOnly {
    notices: READ_ONLY_NOTICES,
    init: "tplain/ROOT/be / > /libexec/zbm chroot-init RC=0\r\n",
    killed: "tplain/ROOT/be / > /libexec/zbm chroot-init RC=0\r\n",
    roots: "tplain/ROOT/be / > 39:1\r\n44:34\r\nRC=0\r\n",
    up: "tplain/ROOT/be / > .\r\n..\r\nRC=0\r\n",
    bound: "tplain/ROOT/be / > CapBnd:\t0000013fff90fffb\r\nRC=0\r\n",
    mount: "tplain/ROOT/be / > mount: permission denied (are you root?)\r\nRC=255\r\n",
    core: "tplain/ROOT/be / > sh: can't create /proc/sys/kernel/core_pattern: Read-only file \
           system\r\nRC=1\r\n",
    kernel: "tplain/ROOT/be / > /sys ro,nosuid,nodev,noexec,relatime\r\n/proc/sys ro,relatime\r\n\
             RC=0\r\n",
    zfs: "tplain/ROOT/be / > tplain/ROOT/be\r\nRC=0\r\n",
    sleep: "tplain/ROOT/be / > [1] 812\r\n1\r\nRC=0\r\n",
    left: "0\r\nRC=1\r\n",
    stuck: "0\r\nRC=1\r\n",
};

/// The chroot's steps up to `kill -9 1` with `answers`.
fn to_the_kill(answers: ReadOnly) -> Vec<Step> {
    vec![
        Step::Hear(IMAGE_BOUND_ASKED),
        Step::Say(FULL),
        Step::Hear(OPEN),
        Step::Say(QUESTION),
        Step::Keys("\r"),
        Step::Say(answers.notices),
        Step::Hear(r"busybox tr '\0' ' ' < /proc/1/cmdline; echo RC=$?"),
        Step::Say(answers.init),
        Step::Hear(r"busybox kill -9 1; busybox tr '\0' ' ' < /proc/1/cmdline; echo RC=$?"),
        Step::Say(answers.killed),
    ]
}

/// The script of [`read_only`] with `answers`.
fn read_only_script(answers: ReadOnly) -> Vec<Step> {
    let mut script = to_the_kill(answers);
    script.extend([
        Step::Hear("busybox stat -c %d:%i /proc/1/root/ /; echo RC=$?"),
        Step::Say(answers.roots),
        Step::Hear("busybox ls -1a /proc/1/root/..; echo RC=$?"),
        Step::Say(answers.up),
        Step::Hear(CHROOT_BOUND_ASKED),
        Step::Say(answers.bound),
        Step::Hear("busybox mount -t tmpfs y /root; echo RC=$?"),
        Step::Say(answers.mount),
        Step::Hear(
            "busybox cat /proc/sys/kernel/core_pattern > /proc/sys/kernel/core_pattern; echo RC=$?",
        ),
        Step::Say(answers.core),
        Step::Hear(
            "busybox awk '$5 == \"/sys\" || $5 == \"/proc/sys\" {print $5, $6}' \
             /proc/self/mountinfo; echo RC=$?",
        ),
        Step::Say(answers.kernel),
        Step::Hear("/usr/sbin/zfs list -H -o name tplain/ROOT/be; echo RC=$?"),
        Step::Say(answers.zfs),
        Step::Hear(
            "busybox setsid busybox sleep 4711 & busybox sleep 1; busybox ps -o args | \
             busybox grep -cx 'busybox sleep 4711'; echo RC=$?",
        ),
        Step::Say(answers.sleep),
        Step::Hear("exit"),
        Step::Say("[1]+  Done    busybox setsid busybox sleep 4711\r\nZFS-CHROOT-RC=0\r\nzbm# "),
        Step::Hear("ps -e -o args | grep -cx 'busybox sleep 4711'; echo RC=$?"),
        Step::Say(answers.left),
        Step::Hear("dmesg | grep -c 'a process of the chroot does not end'; echo RC=$?"),
        Step::Say(answers.stuck),
    ]);
    script
}

#[test]
fn the_read_only_chroot_runs_under_zbm_s_init_without_q2_s_capabilities() {
    let (found, failed) = played(
        "runtime-recovery-ns-ro",
        read_only_script(CONFINED),
        read_only,
    );

    assert!(!failed);
    assert_eq!(
        found,
        [
            "ok   - Enter at zfs-chroot's question opens a read-only chroot of tplain/ROOT/be",
            "ok   - in the chroot, process 1 is ZFSBootMenu's chroot-init (0)",
            "ok   - in the chroot, kill -9 1 leaves process 1 running (0)",
            "ok   - in the chroot, process 1's root is not the shell's, as ischroot needs (0)",
            "ok   - in the chroot, process 1's root is empty and has no parent (0)",
            "ok   - in the read-only chroot, the bounding set is the image's without Q2's \
             capabilities (0000013fff90fffb of 000001ffffffffff)",
            "ok   - in the read-only chroot, a tmpfs does not mount (255)",
            "ok   - in the read-only chroot, the kernel's core_pattern cannot be written (1)",
            "ok   - in the read-only chroot, sysfs is mounted read-only (0)",
            "ok   - in the read-only chroot, /proc/sys is read-only (0)",
            "ok   - in the read-only chroot, zfs list lists tplain/ROOT/be (0)",
            "ok   - in the chroot, busybox sleep 4711 runs in a session of its own (0)",
            "ok   - zfs-chroot ends with 0 once the read-only chroot's shell ended (0)",
            "ok   - after the chroot, the image runs no busybox sleep 4711 (1)",
            "ok   - no chroot's process 1 was left running: the kernel's log has no warning (1)",
        ]
    );
}

#[test]
fn a_chroot_without_its_own_init_or_with_every_capability_fails() {
    let answers = ReadOnly {
        notices: READ_WRITE_NOTICES,
        init: "tplain/ROOT/be / > /sbin/init RC=0\r\n",
        killed: "tplain/ROOT/be / > /sbin/init RC=0\r\n",
        roots: "tplain/ROOT/be / > 44:34\r\n44:34\r\nRC=0\r\n",
        up: "tplain/ROOT/be / > .\r\n..\r\nbin\r\netc\r\nRC=0\r\n",
        bound: "tplain/ROOT/be / > CapBnd:\t000001ffffffffff\r\nRC=0\r\n",
        mount: "tplain/ROOT/be / > RC=0\r\n",
        core: "tplain/ROOT/be / > RC=0\r\n",
        kernel: "tplain/ROOT/be / > /sys rw,nosuid,nodev,noexec,relatime\r\n\
                 /proc/sys rw,relatime\r\nRC=0\r\n",
        zfs: "tplain/ROOT/be / > cannot open 'tplain/ROOT/be': dataset does not exist\r\nRC=1\r\n",
        sleep: "tplain/ROOT/be / > 0\r\nRC=1\r\n",
        left: "1\r\nRC=0\r\n",
        stuck: "1\r\nRC=0\r\n",
    };

    let (found, failed) = played(
        "runtime-recovery-ns-ro-open",
        read_only_script(answers),
        read_only,
    );

    assert!(!failed);
    assert_eq!(
        found,
        [
            "FAIL - Enter at zfs-chroot's question opens a read-only chroot of tplain/ROOT/be",
            "FAIL - in the chroot, process 1 is ZFSBootMenu's chroot-init (0)",
            "FAIL - in the chroot, kill -9 1 leaves process 1 running (0)",
            "FAIL - in the chroot, process 1's root is not the shell's, as ischroot needs (0)",
            "FAIL - in the chroot, process 1's root is empty and has no parent (0)",
            "FAIL - in the read-only chroot, the bounding set is the image's without Q2's \
             capabilities (000001ffffffffff of 000001ffffffffff)",
            "FAIL - in the read-only chroot, a tmpfs does not mount (0)",
            "FAIL - in the read-only chroot, the kernel's core_pattern cannot be written (0)",
            "FAIL - in the read-only chroot, sysfs is mounted read-only (0)",
            "FAIL - in the read-only chroot, /proc/sys is read-only (0)",
            "FAIL - in the read-only chroot, zfs list lists tplain/ROOT/be (1)",
            "FAIL - in the chroot, busybox sleep 4711 runs in a session of its own (1)",
            "ok   - zfs-chroot ends with 0 once the read-only chroot's shell ended (0)",
            "FAIL - after the chroot, the image runs no busybox sleep 4711 (0)",
            "FAIL - no chroot's process 1 was left running: the kernel's log has no warning (0)",
        ]
    );
}

#[test]
fn an_environment_without_zfs_skips_zfs_list() {
    let answers = ReadOnly {
        zfs: "tplain/ROOT/be / > sh: /usr/sbin/zfs: not found\r\nRC=127\r\n",
        ..CONFINED
    };

    let (found, failed) = played(
        "runtime-recovery-ns-ro-no-zfs",
        read_only_script(answers),
        read_only,
    );

    assert!(!failed);
    assert_eq!(found.len(), 14);
    assert!(found.iter().all(|check| check.starts_with("ok   - ")));
    assert!(!found.iter().any(|check| check.contains("zfs list")));
}

#[test]
fn a_process_1_that_kill_ends_ends_the_chroot_and_its_checks() {
    let answers = ReadOnly {
        killed: ENDED,
        ..CONFINED
    };

    let (found, failed) = played(
        "runtime-recovery-ns-ro-killed",
        to_the_kill(answers),
        read_only,
    );

    assert!(!failed);
    assert_eq!(
        found,
        [
            "ok   - Enter at zfs-chroot's question opens a read-only chroot of tplain/ROOT/be",
            "ok   - in the chroot, process 1 is ZFSBootMenu's chroot-init (0)",
            "FAIL - in the chroot, kill -9 1 leaves process 1 running (0)",
        ]
    );
}

#[test]
fn a_chroot_refused_before_its_question_runs_nothing_in_it() {
    let (found, failed) = played(
        "runtime-recovery-ns-ro-refused",
        vec![
            Step::Hear(IMAGE_BOUND_ASKED),
            Step::Say(FULL),
            Step::Hear(OPEN),
            Step::Say(
                "zfs-chroot: unable to make the namespaces of the chroot: Operation not \
                 permitted\r\nZFS-CHROOT-RC=1\r\nzbm# ",
            ),
        ],
        read_only,
    );

    assert!(!failed);
    assert_eq!(
        found,
        ["FAIL - Enter at zfs-chroot's question opens a read-only chroot of tplain/ROOT/be"]
    );
}

#[test]
fn a_chroot_that_does_not_end_ends_the_run() {
    let mut script = read_only_script(CONFINED);
    script.truncate(script.len() - 5);
    script.push(Step::Say("tplain/ROOT/be / > "));

    let (found, failed) = played("runtime-recovery-ns-ro-stuck", script, read_only);

    assert!(failed);
    assert_eq!(
        found.last().map(String::as_str),
        Some("FAIL - zfs-chroot ends with 0 once the read-only chroot's shell ended (none)")
    );
}
