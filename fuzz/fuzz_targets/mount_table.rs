//! The kernel's table of mounts (`/proc/thread-self/mountinfo`), whose mount
//! points and sources hold the names that whoever made a pool chooses (A3,
//! inputs I3 and I5 of docs/dev/threat-model.md), and the mounts that a
//! chroot's copies of ZFSBootMenu's mounts are chosen from. Reading it may
//! not panic or hang; each mount read back has a mount point, and its fields
//! are no longer than the input, since undoing an escape only shortens one.

#![no_main]

use libfuzzer_sys::fuzz_target;
use zbm_tools::mount::table::mounts;

fuzz_target!(|data: &[u8]| {
    for listed in mounts(data) {
        assert!(!listed.point.is_empty());
        let fields = [&listed.root, &listed.point, &listed.kind, &listed.source];
        let read: usize = fields.iter().map(|field| field.len()).sum();
        assert!(read <= data.len());
    }
});
