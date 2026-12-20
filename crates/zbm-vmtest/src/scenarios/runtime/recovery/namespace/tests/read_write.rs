//! The recovery shell's read/write chroot, with the image's `/dev` shared
//! meanwhile.

use pretty_assertions::assert_eq;

use super::*;

/// What the shells answer around and in the read/write chroot.
#[derive(Clone, Copy)]
struct ReadWrite {
    /// The notices of the chroot, after Escape at the question.
    notices: &'static str,
    /// The marks of propagation counted.
    propagation: &'static str,
    /// The chroot's bounding set.
    bound: &'static str,
    /// The mount on `/dev/x`, then the mounts there counted.
    dev_x: &'static str,
    /// The mount on `/root`.
    root: &'static str,
    /// `zfs-chroot`'s end.
    ended: &'static str,
    /// The image's mounts on `/dev/x` counted.
    on_dev_x: &'static str,
    /// The image's mounts compared with those saved.
    same: &'static str,
    /// Whether ZFS has the environment mounted.
    mounted: &'static str,
}

/// The answers of a read/write chroot whose mounts stay in it.
const ISOLATED: ReadWrite = ReadWrite {
    notices: READ_WRITE_NOTICES,
    propagation: "tplain/ROOT/be / > 0\r\nRC=0\r\n",
    bound: "tplain/ROOT/be / > CapBnd:\t000001ffffffffff\r\nRC=0\r\n",
    dev_x: "tplain/ROOT/be / > 1\r\nRC=0\r\n",
    root: "tplain/ROOT/be / > RC=0\r\n",
    ended: ENDED,
    on_dev_x: "0\r\nRC=1\r\n",
    same: "RC=0\r\n",
    mounted: "no\r\nRC=0\r\n",
};

/// Whether the image's `/dev` is shared already, asked.
const DEV_SHARED_ASKED: &str = "awk '$5 == \"/dev\" {for (i = 7; i <= NF && $i != \"-\"; i++) \
    if ($i ~ /^shared:/) s = 1} END {exit !s}' /proc/self/mountinfo; echo RC=$?";

/// The image's `/dev` made private again.
const UNSHARED: &str = "mount --make-private /dev; echo RC=$?";

/// How the image's `/dev` is before the chroot.
#[derive(Clone, Copy, Eq, PartialEq)]
enum Dev {
    /// Private: the chroot's step shares it, then makes it private again.
    Private,
    /// Shared already: the chroot's step leaves it so.
    Shared,
}

/// The chroot's steps up to its question, with the image's `/dev` as `dev`
/// says.
fn to_the_question(dev: Dev) -> Vec<Step> {
    let mut script = vec![Step::Hear(DEV_SHARED_ASKED)];
    if dev == Dev::Shared {
        script.push(Step::Say("RC=0\r\n"));
    } else {
        script.extend([
            Step::Say("RC=1\r\n"),
            Step::Hear("mount --make-shared /dev; echo RC=$?"),
            Step::Say("RC=0\r\n"),
        ]);
    }
    script.extend([
        Step::Hear(SAVE),
        Step::Say("RC=0\r\n"),
        Step::Hear(IMAGE_BOUND_ASKED),
        Step::Say(FULL),
        Step::Hear(OPEN),
        Step::Say(QUESTION),
        Step::Keys("\x1b"),
    ]);
    script
}

/// The script of [`read_write`] with `answers`, with the image's `/dev` as
/// `dev` says.
fn read_write_script(dev: Dev, answers: ReadWrite) -> Vec<Step> {
    let mut script = to_the_question(dev);
    script.extend([
        Step::Say(answers.notices),
        Step::Hear(
            "busybox awk '{for (i = 7; i <= NF && $i != \"-\"; i++) if ($i ~ \
             /^(shared|master|propagate_from):/) n++} END {print n + 0}' /proc/self/mountinfo; \
             echo RC=$?",
        ),
        Step::Say(answers.propagation),
        Step::Hear(CHROOT_BOUND_ASKED),
        Step::Say(answers.bound),
        Step::Hear(
            "busybox mkdir -p /dev/x && busybox mount -t tmpfs x /dev/x && busybox grep -cE \
             '^([^ ]+ ){4}/dev/x ' /proc/self/mountinfo; echo RC=$?",
        ),
        Step::Say(answers.dev_x),
        Step::Hear("busybox mount -t tmpfs y /root; echo RC=$?"),
        Step::Say(answers.root),
        Step::Hear("exit"),
        Step::Say(answers.ended),
        Step::Hear("grep -cE '^([^ ]+ ){4}/dev/x ' /proc/self/mountinfo; echo RC=$?"),
        Step::Say(answers.on_dev_x),
        Step::Hear(SAME),
        Step::Say(answers.same),
        Step::Hear("zfs get -H -o value mounted tplain/ROOT/be; echo RC=$?"),
        Step::Say(answers.mounted),
    ]);
    if dev == Dev::Private {
        script.extend([Step::Hear(UNSHARED), Step::Say("RC=0\r\n")]);
    }
    script
}

/// What [`read_write`] checks when all is well, the last when it shared
/// `/dev` itself.
const ALL_WELL: [&str; 10] = [
    "ok   - Escape at zfs-chroot's question opens a read/write chroot of tplain/ROOT/be",
    "ok   - in the chroot, no mount is shared with another namespace or receives from one (0)",
    "ok   - in the read/write chroot, the bounding set is the image's \
     (000001ffffffffff of 000001ffffffffff)",
    "ok   - in the chroot, a tmpfs mounts on /dev/x, below the bound /dev (0)",
    "ok   - in the read/write chroot, a tmpfs mounts on /root (0)",
    "ok   - zfs-chroot ends with 0 once the read/write chroot's shell ended (0)",
    "ok   - after the chroot, the image's shared /dev has no mount on /dev/x (1)",
    "ok   - after the chroot, the image's mounts are those before it, its /dev/pts among them (0)",
    "ok   - after the chroot, ZFS has tplain/ROOT/be not mounted (0)",
    "ok   - the image's /dev is private again, as it was (0)",
];

#[test]
fn the_read_write_chroot_s_mounts_stay_in_it_with_the_image_s_dev_shared() {
    let (found, failed) = played(
        "runtime-recovery-ns-rw",
        read_write_script(Dev::Private, ISOLATED),
        read_write,
    );

    assert!(!failed);
    assert_eq!(found, ALL_WELL);
}

#[test]
fn a_dev_shared_already_stays_shared() {
    let (found, failed) = played(
        "runtime-recovery-ns-rw-shared",
        read_write_script(Dev::Shared, ISOLATED),
        read_write,
    );

    assert!(!failed);
    assert_eq!(found, ALL_WELL[..9]);
}

#[test]
fn mounts_that_reach_the_image_fail_and_dev_is_made_private_all_the_same() {
    let answers = ReadWrite {
        notices: READ_ONLY_NOTICES,
        propagation: "tplain/ROOT/be / > 41\r\nRC=0\r\n",
        bound: "tplain/ROOT/be / > CapBnd:\t000001ffffdfffff\r\nRC=0\r\n",
        dev_x: "tplain/ROOT/be / > mount: permission denied (are you root?)\r\nRC=255\r\n",
        root: "tplain/ROOT/be / > mount: permission denied (are you root?)\r\nRC=255\r\n",
        ended: "ZFS-CHROOT-RC=1\r\nzbm# ",
        on_dev_x: "1\r\nRC=0\r\n",
        same: "new: 93 /dev/x\r\ngone: 31 /dev/pts\r\nnew: 94 /dev/pts\r\nRC=1\r\n",
        mounted: "yes\r\nRC=0\r\n",
    };

    let (found, failed) = played(
        "runtime-recovery-ns-rw-leaked",
        read_write_script(Dev::Private, answers),
        read_write,
    );

    assert!(!failed);
    assert_eq!(
        found,
        [
            "FAIL - Escape at zfs-chroot's question opens a read/write chroot of tplain/ROOT/be",
            "FAIL - in the chroot, no mount is shared with another namespace or receives from one \
             (0)",
            "FAIL - in the read/write chroot, the bounding set is the image's \
             (000001ffffdfffff of 000001ffffffffff)",
            "FAIL - in the chroot, a tmpfs mounts on /dev/x, below the bound /dev (255)",
            "FAIL - in the read/write chroot, a tmpfs mounts on /root (255)",
            "FAIL - zfs-chroot ends with 0 once the read/write chroot's shell ended (1)",
            "FAIL - after the chroot, the image's shared /dev has no mount on /dev/x (0)",
            "FAIL - after the chroot, the image's mounts are those before it, its /dev/pts among \
             them (1)",
            "FAIL - after the chroot, ZFS has tplain/ROOT/be not mounted (0)",
            "ok   - the image's /dev is private again, as it was (0)",
        ]
    );
}

#[test]
fn a_read_write_chroot_that_does_not_open_makes_dev_private_again() {
    let mut script = to_the_question(Dev::Private);
    script.extend([
        Step::Say("zfs-chroot: failed to mount tplain/ROOT/be\r\nZFS-CHROOT-RC=1\r\nzbm# "),
        Step::Hear(UNSHARED),
        Step::Say("RC=0\r\n"),
    ]);

    let (found, failed) = played("runtime-recovery-ns-rw-shut", script, read_write);

    assert!(!failed);
    assert_eq!(
        found,
        [
            "FAIL - Escape at zfs-chroot's question opens a read/write chroot of tplain/ROOT/be",
            "ok   - the image's /dev is private again, as it was (0)",
        ]
    );
}

#[test]
fn a_step_that_cannot_be_done_with_dev_shared_makes_it_private_all_the_same() {
    let (found, failed) = played(
        "runtime-recovery-ns-rw-unsaved",
        vec![
            Step::Hear(DEV_SHARED_ASKED),
            Step::Say("RC=1\r\n"),
            Step::Hear("mount --make-shared /dev; echo RC=$?"),
            Step::Say("RC=0\r\n"),
            Step::Hear(SAVE),
            Step::Say("sh: /tmp/zbmtest-mounts: No space left on device\r\nRC=1\r\n"),
            Step::Hear(UNSHARED),
            Step::Say("RC=0\r\n"),
        ],
        read_write,
    );

    assert!(failed);
    assert_eq!(
        found,
        ["FAIL - command failed: awk '{print $1, $5}' /proc/self/mountinfo > /tmp/zbmtest-mounts"]
    );
}

#[test]
fn a_dev_that_cannot_be_shared_ends_the_run_before_the_chroot() {
    let (found, failed) = played(
        "runtime-recovery-ns-rw-unshared",
        vec![
            Step::Hear(DEV_SHARED_ASKED),
            Step::Say("RC=1\r\n"),
            Step::Hear("mount --make-shared /dev; echo RC=$?"),
            Step::Say("mount: /dev: not mount point or bad option.\r\nRC=32\r\n"),
        ],
        read_write,
    );

    assert!(failed);
    assert_eq!(found, ["FAIL - command failed: mount --make-shared /dev"]);
}
