//! The copies of ZFSBootMenu's mounts in a chroot's new mount namespace
//! that pin a filesystem: every ZFS mount, such as another environment's
//! dataset, and every mount whose source is a device below `/dev/`, such
//! as the EFI system partition or a key device. They are detached from the
//! namespace before the chroot's root is mounted, so that the namespace
//! does not hold them, and ZFSBootMenu can still unmount them and export
//! their pools while the chroot is open. That does not keep the chroot's
//! shell from mounting them again. The virtual file systems stay: `/proc`,
//! which the thread's own reads of its tables need; `/sys`, where the
//! host's `efivarfs` is; `/dev` and `/tmp`, which are bound into the
//! chroot; and `/run`.

use std::cmp::Reverse;
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use zbm_platform::Files;
use zbm_tools::mount::inside::InRoot;
use zbm_tools::mount::table::{Listed, MOUNTINFO, mounts};

/// Detaches, with `files`, each copy in the calling thread's mount
/// namespace that pins a filesystem ([`is_pinning`]), as the namespace's
/// table lists them: shallowest first, and of two on one path the upper,
/// listed later, first, so that a detach by the path takes that copy. A
/// copy mounted on one detached already, directly or through other mounts
/// ([`is_on_any`]), went with it and is skipped; a copy whose path only
/// starts with a detached one's is not. A copy under a mount on its path
/// that pins nothing is skipped too: a detach by the path would take that
/// mount. A copy whose path passes through a symbolic link, or could not
/// be walked ([`InRoot::first_link`]), and one whose detach fails, are
/// left, with a debug line.
pub(super) fn detach(files: &dyn Files) {
    let table = match files.read(Path::new(MOUNTINFO)) {
        Ok(table) => table,
        Err(error) => {
            tracing::debug!(%error, "the chroot keeps the copies of the mounts");
            return;
        }
    };
    let listed: Vec<Listed> = mounts(&table).collect();
    let mut copies: Vec<(usize, &Listed, PathBuf)> = listed
        .iter()
        .enumerate()
        .filter(|&(at, copy)| {
            is_pinning(copy) && is_topmost(listed.iter().skip(at.saturating_add(1)), copy)
        })
        .map(|(at, copy)| (at, copy, PathBuf::from(OsStr::from_bytes(&copy.point))))
        .collect();
    copies.sort_by_key(|(at, _, path)| (path.components().count(), Reverse(*at)));
    let mut detached: Vec<u64> = Vec::new();
    for (_, copy, path) in copies {
        if is_on_any(&listed, copy, &detached) {
            continue;
        }
        if let Some(why) = obstacle(files, &path) {
            let path = path.display();
            tracing::debug!(%path, why, "a copy of a mount is left in the chroot");
            continue;
        }
        match files.detach(&path) {
            Ok(()) => detached.push(copy.id),
            Err(error) => {
                let path = path.display();
                tracing::debug!(%path, %error, "a copy of a mount is left in the chroot");
            }
        }
    }
}

/// Whether `copy` is on one of the mounts `detached`, or on a mount that
/// is, as the parents of `listed` show: its detach took `copy` too.
fn is_on_any(listed: &[Listed], copy: &Listed, detached: &[u64]) -> bool {
    let mut parent = copy.parent;
    // One step a listed mount at most: a table with a cycle ends too.
    for _ in 0..listed.len() {
        if detached.contains(&parent) {
            return true;
        }
        match listed.iter().find(|mount| mount.id == parent) {
            Some(mount) => parent = mount.parent,
            None => return false,
        }
    }
    false
}

/// Whether `copy` pins a filesystem: it is not the root, and it is a ZFS
/// mount or its source is a device below `/dev/`.
fn is_pinning(copy: &Listed) -> bool {
    copy.point != b"/" && (copy.kind == b"zfs" || copy.source.starts_with(b"/dev/"))
}

/// Whether every mount listed `after` `copy` on its path pins a
/// filesystem too: a later mount on the same path is on top of it, and
/// detaching the path takes the topmost.
fn is_topmost<'l>(mut after: impl Iterator<Item = &'l Listed>, copy: &Listed) -> bool {
    after.all(|later| later.point != copy.point || is_pinning(later))
}

/// Why `path` is not to be detached by its name: it has `..`, or a name on
/// its way from `/` is a symbolic link or could not be read.
fn obstacle(files: &dyn Files, path: &Path) -> Option<String> {
    let Some(names) = InRoot::new(path) else {
        return Some("it has ..".to_owned());
    };
    match names.first_link(files, Path::new("/")) {
        Ok(None) => None,
        Ok(Some((link, target))) => Some(format!(
            "{} is a link to {}",
            link.in_chroot().display(),
            target.display()
        )),
        Err(error) => Some(error.to_string()),
    }
}
