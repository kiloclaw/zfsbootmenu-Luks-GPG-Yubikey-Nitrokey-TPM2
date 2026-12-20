use pretty_assertions::assert_eq;

use super::*;
use crate::expect::{SCREEN, regex};
use crate::testing::{Step, checks, cleanup, scripted, settings};

mod read_only;
mod read_write;

/// The question as the console shows it.
const QUESTION: &str = "\x1b[H\x1b[2J[ESCAPE] Enter r/w chroot\r\n[RETURN] Enter r/o chroot\r\n\
    \r\nEntering chroot in 10 seconds";

/// The notices of a read-only chroot of `tplain`'s environment, and its
/// prompt.
const READ_ONLY_NOTICES: &str = "\x1b[H\x1b[2J* tplain/ROOT/be is mounted read-only\r\n\
    * /tmp is mounted read/write\r\n\r\ntplain/ROOT/be / > ";

/// The same of a read/write chroot.
const READ_WRITE_NOTICES: &str = "\x1b[H\x1b[2J* tplain/ROOT/be is mounted read/write\r\n\
    * /tmp is mounted read/write\r\n\r\ntplain/ROOT/be / > ";

/// The recovery shell's chroot of `tplain`'s environment.
const OPEN: &str = "zfs-chroot tplain/ROOT/be; echo ZFS-CHROOT-RC=$?";

/// The image's bounding set, asked for.
const IMAGE_BOUND_ASKED: &str = "grep CapBnd /proc/self/status; echo RC=$?";

/// The image's bounding set: every capability of Linux 7.3.
const FULL: &str = "CapBnd:\t000001ffffffffff\r\nRC=0\r\n";

/// The chroot's bounding set, asked for.
const CHROOT_BOUND_ASKED: &str = "busybox grep CapBnd /proc/self/status; echo RC=$?";

/// `zfs-chroot`'s end once the shell left, and the recovery shell's prompt.
const ENDED: &str = "ZFS-CHROOT-RC=0\r\nzbm# ";

/// The recovery shell's save of the image's mounts, as [`SAVE_MOUNTS`]
/// sends it.
pub(in super::super) const SAVE: &str =
    "awk '{print $1, $5}' /proc/self/mountinfo > /tmp/zbmtest-mounts; echo RC=$?";

/// The recovery shell's comparison of the image's mounts with those saved,
/// as [`SAME_MOUNTS`] sends it.
pub(in super::super) const SAME: &str = "awk 'FILENAME == ARGV[1] {seen[$0] = 1; next} \
    {line = $1 \" \" $5; if (line in seen) delete seen[line]; else {print \"new: \" line; n++}} \
    END {for (line in seen) {print \"gone: \" line; n++}; exit (n > 0)}' \
    /tmp/zbmtest-mounts /proc/self/mountinfo; echo RC=$?";

/// Plays `script` against `step`; the checks it recorded, and whether it
/// ended with an error.
fn played(
    name: &str,
    script: Vec<Step>,
    step: fn(&Test, &mut Vm<'_>) -> Result<()>,
) -> (Vec<String>, bool) {
    let settings = settings(name);
    let test = Test::new(&settings, "runtime-rust-recovery").unwrap();
    let (mut vm, guest) = scripted(&test, script);

    let failed = step(&test, &mut vm).is_err();

    drop(vm);
    assert_eq!(guest.finish(), Vec::<String>::new());
    let found = checks(&test);
    cleanup(&settings);
    (found, failed)
}

/// What the recovery shell prints for [`ZBM_THREADS`]: `said`.
fn threads_script(said: &'static str) -> Vec<Step> {
    vec![
        Step::Hear(
            "r=$(readlink /proc/1/ns/mnt); n=0; o=0; for p in /proc/[0-9]*; do e=$(readlink \
             $p/exe) && [ \"${e##*/}\" = zbm ] || continue; for t in $p/task/*; do m=$(readlink \
             $t/ns/mnt) || continue; n=$((n + 1)); [ \"$m\" = \"$r\" ] || o=$((o + 1)); done; \
             done; echo \"ZBM-THREADS=$n ELSEWHERE=$o\"; echo RC=$?",
        ),
        Step::Say(said),
    ]
}

#[test]
fn after_the_menu_s_chroot_every_thread_of_zbm_is_in_the_image_s_namespace() {
    let (found, failed) = played(
        "runtime-recovery-ns-menu",
        threads_script("ZBM-THREADS=7 ELSEWHERE=0\r\nRC=0\r\n"),
        after_the_menu_s_chroot,
    );

    assert!(!failed);
    assert_eq!(
        found,
        [
            "ok   - after the menu's chroot, every thread of ZFSBootMenu is in the image's mount \
          namespace (7 threads, 0 elsewhere)"
        ]
    );
}

#[test]
fn a_thread_left_in_the_chroot_s_namespace_or_none_counted_fails() {
    let (stranded, _) = played(
        "runtime-recovery-ns-menu-stranded",
        threads_script("ZBM-THREADS=7 ELSEWHERE=1\r\nRC=0\r\n"),
        after_the_menu_s_chroot,
    );
    let (none, _) = played(
        "runtime-recovery-ns-menu-none",
        threads_script("ZBM-THREADS=0 ELSEWHERE=0\r\nRC=0\r\n"),
        after_the_menu_s_chroot,
    );
    let (unread, _) = played(
        "runtime-recovery-ns-menu-unread",
        threads_script("brush: syntax error\r\nRC=2\r\n"),
        after_the_menu_s_chroot,
    );

    assert_eq!(
        [stranded, none, unread].concat(),
        [
            "FAIL - after the menu's chroot, every thread of ZFSBootMenu is in the image's mount \
             namespace (7 threads, 1 elsewhere)",
            "FAIL - after the menu's chroot, every thread of ZFSBootMenu is in the image's mount \
             namespace (0 threads, 0 elsewhere)",
            "FAIL - after the menu's chroot, every thread of ZFSBootMenu is in the image's mount \
             namespace (none counted)",
        ]
    );
}

#[test]
fn the_threads_are_counted_from_their_line() {
    assert_eq!(threads("x\nZBM-THREADS=12 ELSEWHERE=3\n"), Some((12, 3)));
    assert_eq!(threads("ZBM-THREADS=12"), None);
    assert_eq!(threads("ZBM-THREADS=x ELSEWHERE=0"), None);
    assert_eq!(threads(""), None);
}

#[test]
fn a_bounding_set_is_read_after_its_name() {
    assert_eq!(
        bounding_set("tplain/ROOT/be / > CapBnd:\t000001ffffffffff"),
        Some(0x1ff_ffff_ffff)
    );
    assert_eq!(bounding_set("CapBnd:\tzz"), None);
    assert_eq!(bounding_set("CapEff:\t0000000000000000"), None);
    assert_eq!(hex(Some(0x13f_ff90_fffb)), "0000013fff90fffb");
    assert_eq!(hex(None), "none");
}

#[test]
fn q2_is_the_nine_capabilities_of_the_maintainer_s_answer() {
    assert_eq!(Q2.count_ones(), 9);
    assert_eq!(Q2, 0xc0_006f_0004);
    assert_eq!(0x1ff_ffff_ffff & !Q2, 0x13f_ff90_fffb);
}

#[test]
fn process_1_is_chroot_init_by_its_argument() {
    assert!(is_chroot_init(
        "tplain/ROOT/be / > /libexec/zbm chroot-init "
    ));
    assert!(is_chroot_init("/usr/libexec/zbm chroot-init"));
    assert!(!is_chroot_init("tplain/ROOT/be / > /sbin/init "));
    assert!(!is_chroot_init("chroot-init"));
    assert!(!is_chroot_init(""));
}

#[test]
fn two_roots_are_two_devices_and_inodes_that_differ() {
    assert!(has_two_roots("tplain/ROOT/be / > 39:1\n44:34"));
    assert!(!has_two_roots("44:34\n44:34"));
    assert!(!has_two_roots("44:34"));
    assert!(!has_two_roots("39:1\n44:34\n45:1"));
    assert!(!has_two_roots(
        "stat: can't stat '/proc/1/root/': Permission denied\n44:34"
    ));
    assert!(!has_two_roots(":1\n44:"));
}

#[test]
fn a_read_only_mount_has_ro_first_among_its_options() {
    let said = "tplain/ROOT/be / > /sys ro,nosuid\n/proc/sys rw,relatime";

    assert!(is_read_only(said, "/sys"));
    assert!(!is_read_only(said, "/proc/sys"));
    assert!(!is_read_only("/sys nosuid,ro", "/sys"));
    assert!(!is_read_only("/sys", "/sys"));
}

#[test]
fn only_an_exit_status_shows_that_zfs_chroot_ended() {
    let ended = regex(CHROOT_EXITED).unwrap();

    assert!(!ended.is_match(SHELL_CHROOT));
    assert!(!ended.is_match("ZFS-CHROOT-RC=1"));
    assert_eq!(&ended.captures("ZFS-CHROOT-RC=1\r\nzbm# ").unwrap()[1], "1");
}

#[test]
fn the_anchors_name_tplain_s_environment_and_the_sleep() {
    assert_eq!(ROOT_PROMPT, format!("{SCREEN}{ROOT} / > "));
    assert_eq!(
        SHELL_CHROOT,
        format!("zfs-chroot {ROOT}; echo ZFS-CHROOT-RC=$?")
    );
    assert_eq!(ZFS_LIST, format!("/usr/sbin/zfs list -H -o name {ROOT}"));
    assert_eq!(ROOT_MOUNTED, format!("zfs get -H -o value mounted {ROOT}"));
    assert!(LEAVE_SLEEP.ends_with(&format!("grep -cx '{SLEEP}'")));
    assert!(LEFT_BEHIND.ends_with(&format!("grep -cx '{SLEEP}'")));
    assert_eq!(SAVE, format!("{SAVE_MOUNTS}; echo RC=$?"));
    assert_eq!(SAME, format!("{SAME_MOUNTS}; echo RC=$?"));
}
