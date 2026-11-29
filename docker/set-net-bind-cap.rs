//! Build-time helper: grants a file `cap_net_bind_service=+ep`, i.e. what
//! `setcap 'cap_net_bind_service=+ep' FILE` does, without needing libcap
//! (and therefore apt) in the image build. Compiled with plain `rustc`.
//!
//! Usage: set-net-bind-cap FILE

use std::ffi::CString;
use std::os::raw::{c_char, c_int, c_void};
use std::os::unix::ffi::OsStrExt;

unsafe extern "C" {
    fn setxattr(
        path: *const c_char,
        name: *const c_char,
        value: *const c_void,
        size: usize,
        flags: c_int,
    ) -> c_int;
}

const VFS_CAP_REVISION_2: u32 = 0x0200_0000;
const VFS_CAP_FLAGS_EFFECTIVE: u32 = 0x0000_0001;
const CAP_NET_BIND_SERVICE: u32 = 10;

fn main() {
    let path = std::env::args_os().nth(1).expect("usage: set-net-bind-cap FILE");
    // struct vfs_cap_data { le32 magic_etc; struct { le32 permitted, inheritable; } data[2]; }
    let words = [
        VFS_CAP_REVISION_2 | VFS_CAP_FLAGS_EFFECTIVE,
        1 << CAP_NET_BIND_SERVICE, // data[0].permitted
        0,                         // data[0].inheritable
        0,                         // data[1].permitted
        0,                         // data[1].inheritable
    ];
    let value: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
    let c_path = CString::new(path.as_bytes()).expect("path contains NUL");
    let name = CString::new("security.capability").unwrap();
    let rc = unsafe {
        setxattr(
            c_path.as_ptr(),
            name.as_ptr(),
            value.as_ptr().cast(),
            value.len(),
            0,
        )
    };
    if rc != 0 {
        eprintln!(
            "set-net-bind-cap: {}: {}",
            path.to_string_lossy(),
            std::io::Error::last_os_error()
        );
        std::process::exit(1);
    }
}
