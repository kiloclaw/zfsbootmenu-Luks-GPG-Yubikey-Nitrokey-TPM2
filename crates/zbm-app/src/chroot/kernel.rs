//! The kernel's file systems in a chroot, as `zfs-chroot` mounted them:
//! this system's `/tmp`, a `proc` of the chroot's process ID namespace, a
//! `sysfs` and this system's `/dev` below the root, the `proc`'s `sys` and
//! the `sysfs` read-only in a read-only chroot, which has no `proc` where
//! its `sys` cannot be made read-only; on EFI, an `efivarfs` on
//! the chroot's `sysfs`; and a `devpts` on its `/dev`. Each mount point
//! is walked right before its mount ([`obstacle`]): one that is a symbolic
//! link, or passes through one, is not mounted, and a notice says why. A
//! mount that fails is left out, as `zfs-chroot` left it. Each mount is
//! left as soon as it is made: the end of the chroot's mount namespace
//! takes it.
//!
//! This system's `/tmp` is bound alone, without the mounts below it, but
//! its directories are this system's: removing one that is a mount point
//! in ZFSBootMenu's namespace alone detaches that mount there too. So
//! ZFSBootMenu mounts nothing below `/tmp`: its key devices are mounted
//! below `/run/zfsbootmenu-keys` (`zbm_luks::keyfile`), and this system's
//! `/run` is not bound (the name servers' `tmpfs` is the chroot's own).

use std::io;
use std::path::{Path, PathBuf};

use zbm_tools::mount::{HostEfivars, Mount, Mounted};

use super::{Mounts, not_mounted, notice, obstacle};

/// The directories below the root that the kernel's file systems and
/// this system's cover, in the order mounted.
pub(super) const MOUNT_POINTS: [&str; 4] = ["tmp", "proc", "sys", "dev"];

/// Where this system's EFI variables are, and where a chroot's are below
/// its root.
const EFIVARS: &str = "/sys/firmware/efi/efivars";

/// Mounts the kernel's file systems with `mount` below the root at `at`,
/// in the chroot's mode, read/write when `writable`, with a notice in
/// `mounts` for each one refused: `/tmp`, which `mounts` records,
/// `/proc`, of the process ID namespace of `mounts`, with its `sys`
/// read-only unless `writable` ([`proc_sys_read_only`]), `/sys`,
/// read-only unless `writable`, and `/dev`; then, on EFI, an `efivarfs`
/// only where the chroot's `sysfs` is mounted, and a `devpts` only where
/// `/dev` is bound and has `pts`.
///
/// # Errors
///
/// When the `proc` of a read-only chroot, whose `sys` stays writable,
/// cannot be detached: the chroot is refused then, before any of its
/// programs runs.
pub(super) fn mount<'c>(
    mount: Mount<'c>,
    at: &Path,
    writable: bool,
    mounts: &mut Mounts<'c>,
) -> io::Result<()> {
    let [tmp, proc, sys, dev] = MOUNT_POINTS;
    let bound_tmp = on(mounts, at, tmp, |target| {
        mount.bind(Path::new("/tmp"), target)
    });
    mounts.tmp = bound_tmp.is_some();
    let pids = mounts.pids.clone();
    let proc = on(mounts, at, proc, |target| mount.proc(target, Some(&pids)));
    if let Some(proc) = proc
        && !writable
    {
        proc_sys_read_only(mount, at, &proc, mounts)?;
    }
    let sysfs = on(mounts, at, sys, |target| {
        if writable {
            mount.sysfs(target)
        } else {
            mount.sysfs_read_only(target)
        }
    });
    let bound_dev = on(mounts, at, dev, |target| {
        mount.bind(Path::new("/dev"), target)
    });
    if sysfs.is_some() {
        efivarfs(mount, at, writable, mounts);
    }
    if bound_dev.is_some()
        && let Some(pts) = allowed(mounts, at, "dev/pts", "/dev/pts")
        && mounts.files.is_dir(&pts)
        && let Ok(devpts) = mount.devpts(&pts)
    {
        let _ = devpts.leave();
    }
    Ok(())
}

/// Binds `proc/sys` below the root at `at` on itself, read-only, where
/// nothing is in the way ([`allowed`]): in a read-only chroot, whose
/// programs keep the right to write what root may write, the kernel's
/// settings stay as they are. Where that fails, the `proc` mounted on
/// `proc` is detached, with a bind left read/write on its `sys`, and a
/// notice says so: some settings, as `kernel.core_pattern`, have the
/// kernel run a program of the chroot's choice outside it.
///
/// # Errors
///
/// When the `proc` cannot be detached.
fn proc_sys_read_only<'c>(
    mount: Mount<'c>,
    at: &Path,
    proc: &Path,
    mounts: &mut Mounts<'c>,
) -> io::Result<()> {
    if let Some(sys) = allowed(mounts, at, "proc/sys", "/proc/sys") {
        match mount.bind_read_only(&sys, &sys) {
            Ok(bound) => {
                let _ = bound.leave();
                return Ok(());
            }
            Err(refused) => {
                if let Some(writable) = refused.writable {
                    let _ = writable.leave();
                }
                tracing::warn!(
                    code = refused.code,
                    "/proc/sys cannot be made read-only in the chroot"
                );
            }
        }
    }
    mounts.files.detach(proc)?;
    let why = "its sys could not be made read-only";
    mounts.notices.push(not_mounted("/proc", why));
    Ok(())
}

/// Mounts with `how` on `path` below the root at `at` where nothing is in
/// the way ([`allowed`]), and leaves it: the mount point, where it is
/// mounted.
fn on<'c>(
    mounts: &mut Mounts<'c>,
    at: &Path,
    path: &str,
    how: impl FnOnce(&Path) -> Result<Mounted<'c>, i32>,
) -> Option<PathBuf> {
    let target = allowed(mounts, at, path, &format!("/{path}"))?;
    match how(&target) {
        Ok(mounted) => {
            let _ = mounted.leave();
            Some(target)
        }
        Err(code) => {
            tracing::debug!(code, path, "not mounted in the chroot");
            None
        }
    }
}

/// `path` below the root at `at`, where nothing is in the way of a mount
/// on it ([`obstacle`]); `None`, and the notice that `what` is not
/// mounted and why in `mounts`, otherwise.
fn allowed(mounts: &mut Mounts<'_>, at: &Path, path: &str, what: &str) -> Option<PathBuf> {
    let target = at.join(path);
    match obstacle(mounts.files, at, &target) {
        None => Some(target),
        Some(why) => {
            tracing::debug!(path, why, "refused in the chroot");
            mounts.notices.push(not_mounted(what, &why));
            None
        }
    }
}

/// On EFI, an `efivarfs` on the chroot's `sysfs` below the root at `at`,
/// in the chroot's mode, and this system's, where it is mounted,
/// remounted in that mode until `mounts` is dropped, since the chroot's
/// shares its superblock. This system's is
/// left alone when the chroot's mount point is refused, and set back to
/// read-only at once, before the shell, when the chroot's does not mount.
/// Where this system has none mounted, the chroot's is the only one, and
/// it ends with the chroot's mount namespace.
fn efivarfs<'c>(mount: Mount<'c>, at: &Path, writable: bool, mounts: &mut Mounts<'c>) {
    let files = mounts.files;
    if !files.is_dir(Path::new("/sys/firmware/efi")) {
        return;
    }
    let Some(inside) = allowed(mounts, at, EFIVARS.trim_start_matches('/'), "efivarfs") else {
        return;
    };
    let mode = if writable { "rw" } else { "ro" };
    let host = if zbm_bootenv::is_mount_point(files, EFIVARS) {
        match HostEfivars::remount(mount, mode) {
            Ok(host) => Some(host),
            Err(_) => return,
        }
    } else {
        None
    };
    match mount.efivarfs_in(&inside, mode) {
        Ok(efivarfs) => {
            let _ = efivarfs.leave();
            mounts.notices.push(notice("efivarfs", writable));
            mounts.host = host;
        }
        Err(code) => {
            // This system's, if it was remounted, is read-only again.
            drop(host);
            tracing::debug!(code, "no efivarfs in the chroot");
        }
    }
}
