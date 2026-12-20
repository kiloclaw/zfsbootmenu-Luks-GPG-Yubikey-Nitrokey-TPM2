//! Tests of the defaults of the ports that make and leave the namespaces.
//!
//! They are integration tests because the fakes of `zbm-testkit` implement
//! the traits of this crate as other crates see it.

#![allow(
    clippy::unwrap_used,
    reason = "tests fail loudly when a step cannot be done"
)]

use std::io;
use std::path::Path;

use zbm_platform::files::Files as _;
use zbm_testkit::redirect::Redirect;

#[test]
fn only_the_real_files_detach_a_mount() {
    let error = Redirect::new(&[]).detach(Path::new("/mnt")).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::Unsupported);
}
