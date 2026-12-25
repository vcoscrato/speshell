//! What std::os::unix adds, as far as the shell asks for it.
pub mod net {
    pub use crate::net::{SocketAddr, UnixListener, UnixStream};
}

pub mod process {
    use ::std::io;

    use crate::process::{Command, ExitStatus};

    pub trait CommandExt {
        unsafe fn pre_exec(&mut self, f: impl FnMut() -> io::Result<()>) -> &mut Self;
        fn process_group(&mut self, group: i32) -> &mut Self;
    }

    impl CommandExt for Command {
        unsafe fn pre_exec(&mut self, _: impl FnMut() -> io::Result<()>) -> &mut Self {
            self
        }
        fn process_group(&mut self, _: i32) -> &mut Self {
            self
        }
    }

    pub trait ExitStatusExt {
        fn signal(&self) -> Option<i32>;
    }

    impl ExitStatusExt for ExitStatus {
        fn signal(&self) -> Option<i32> {
            None
        }
    }
}

pub mod ffi {
    use ::std::ffi::{OsStr, OsString};

    pub trait OsStringExt {
        fn from_vec(bytes: Vec<u8>) -> Self;
    }

    impl OsStringExt for OsString {
        fn from_vec(bytes: Vec<u8>) -> OsString {
            String::from_utf8_lossy(&bytes).into_owned().into()
        }
    }

    pub trait OsStrExt {
        fn as_bytes(&self) -> &[u8];
    }

    impl OsStrExt for OsStr {
        fn as_bytes(&self) -> &[u8] {
            self.as_encoded_bytes()
        }
    }
}

pub mod fs {
    use crate::fs::{DirBuilder, FileType, Metadata, OpenOptions, Permissions};

    pub trait FileTypeExt {
        fn is_socket(&self) -> bool;
    }

    impl FileTypeExt for FileType {
        fn is_socket(&self) -> bool {
            false
        }
    }

    pub trait DirBuilderExt {
        fn mode(&mut self, mode: u32) -> &mut Self;
    }

    impl DirBuilderExt for DirBuilder {
        fn mode(&mut self, _: u32) -> &mut Self {
            self
        }
    }

    pub trait OpenOptionsExt {
        fn mode(&mut self, mode: u32) -> &mut Self;
        fn custom_flags(&mut self, flags: i32) -> &mut Self;
    }

    impl OpenOptionsExt for OpenOptions {
        fn mode(&mut self, _: u32) -> &mut Self {
            self
        }
        fn custom_flags(&mut self, _: i32) -> &mut Self {
            self
        }
    }

    pub trait PermissionsExt {
        fn mode(&self) -> u32;
        fn from_mode(mode: u32) -> Self;
    }

    impl PermissionsExt for Permissions {
        fn mode(&self) -> u32 {
            0o755
        }
        fn from_mode(_: u32) -> Self {
            Permissions
        }
    }

    pub trait MetadataExt {
        fn dev(&self) -> u64;
        fn ino(&self) -> u64;
    }

    impl MetadataExt for Metadata {
        fn dev(&self) -> u64 {
            1
        }
        fn ino(&self) -> u64 {
            self.ino
        }
    }
}
