//! What kind of file system a path is on: a local disk or a network share.

use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FsFamily {
    Local,
    Nfs,
    Smb,
    Fuse,
    OtherNetwork,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FsKind {
    pub family: FsFamily,
    pub name: String,
}

impl FsKind {
    /// Local disks only. NFS, SMB, FUSE and other network file systems are not local.
    pub fn is_local(&self) -> bool {
        self.family == FsFamily::Local
    }

    /// What is written there stays in memory, and in swap where there is one.
    pub fn is_memory(&self) -> bool {
        matches!(self.name.as_str(), "tmpfs" | "ramfs")
    }

    /// The kind a file system type name stands for. Used for the macOS
    /// `f_fstypename` and for test overrides.
    pub fn from_name(name: &str) -> FsKind {
        let lower = name.to_ascii_lowercase();
        let family = match lower.as_str() {
            "nfs" | "nfs4" => FsFamily::Nfs,
            "smbfs" | "smb" | "smb2" | "smb3" | "cifs" => FsFamily::Smb,
            "fuse" | "fuseblk" | "osxfuse" | "macfuse" | "fusefs" => FsFamily::Fuse,
            s if s.starts_with("fuse.") || s.starts_with("osxfuse") || s.starts_with("macfuse") => FsFamily::Fuse,
            "afs" | "kafs" | "afpfs" | "webdav" | "ftp" | "ceph" | "9p" | "coda" | "ncp" | "ncpfs" | "ocfs2" | "gfs2"
            | "lustre" => FsFamily::OtherNetwork,
            _ => FsFamily::Local,
        };
        FsKind {
            family,
            name: name.to_owned(),
        }
    }
}

fn kind(family: FsFamily, name: &str) -> FsKind {
    FsKind {
        family,
        name: name.to_owned(),
    }
}

/// The Linux `f_type` magic numbers, as a table. Compiled everywhere so it can be tested everywhere.
#[allow(dead_code, reason = "called on Linux only, tested everywhere")]
fn from_linux_magic(magic: u32) -> FsKind {
    match magic {
        0x6969 => kind(FsFamily::Nfs, "nfs"),
        0x517B => kind(FsFamily::Smb, "smb"),
        0xFF53_4D42 => kind(FsFamily::Smb, "cifs"),
        0xFE53_4D42 => kind(FsFamily::Smb, "smb2"),
        0x6573_5546 => kind(FsFamily::Fuse, "fuse"),
        0x5346_414F => kind(FsFamily::OtherNetwork, "afs"),
        0x6B41_4653 => kind(FsFamily::OtherNetwork, "kafs"),
        0x00C3_6400 => kind(FsFamily::OtherNetwork, "ceph"),
        0x7375_7245 => kind(FsFamily::OtherNetwork, "coda"),
        0x564C => kind(FsFamily::OtherNetwork, "ncp"),
        0x0102_1997 => kind(FsFamily::OtherNetwork, "9p"),
        0x7461_636F => kind(FsFamily::OtherNetwork, "ocfs2"),
        0x0116_1970 => kind(FsFamily::OtherNetwork, "gfs2"),
        0x0BD0_0BD0 => kind(FsFamily::OtherNetwork, "lustre"),
        0xEF53 => kind(FsFamily::Local, "ext4"),
        0x5846_5342 => kind(FsFamily::Local, "xfs"),
        0x9123_683E => kind(FsFamily::Local, "btrfs"),
        0x0102_1994 => kind(FsFamily::Local, "tmpfs"),
        0x8584_58F6 => kind(FsFamily::Local, "ramfs"),
        0x794C_7630 => kind(FsFamily::Local, "overlay"),
        0x2FC1_2FC1 => kind(FsFamily::Local, "zfs"),
        other => kind(FsFamily::Local, &format!("0x{other:x}")),
    }
}

/// The macOS decision: a type name we do not know that is not mounted
/// `MNT_LOCAL` is some network file system.
#[allow(dead_code, reason = "called on macOS only, tested everywhere")]
fn from_apple(name: &str, flags: u32) -> FsKind {
    let found = FsKind::from_name(name);
    if found.family == FsFamily::Local && (flags & 0x0000_1000) == 0 {
        return FsKind {
            family: FsFamily::OtherNetwork,
            name: found.name,
        };
    }
    found
}

/// What kind of file system `path` (which must exist) is on.
#[cfg(target_os = "linux")]
pub fn fs_kind(path: &Path) -> std::io::Result<FsKind> {
    let st = rustix::fs::statfs(path).map_err(std::io::Error::from)?;
    let magic = (st.f_type as u64 & 0xFFFF_FFFF) as u32;
    Ok(from_linux_magic(magic))
}

/// What kind of file system `path` (which must exist) is on.
#[cfg(target_vendor = "apple")]
pub fn fs_kind(path: &Path) -> std::io::Result<FsKind> {
    let st = rustix::fs::statfs(path).map_err(std::io::Error::from)?;
    let bytes: Vec<u8> = st.f_fstypename.iter().take_while(|c| **c != 0).map(|c| *c as u8).collect();
    let name = String::from_utf8_lossy(&bytes).into_owned();
    Ok(from_apple(&name, st.f_flags))
}

/// What kind of file system `path` (which must exist) is on.
#[cfg(not(any(target_os = "linux", target_vendor = "apple")))]
pub fn fs_kind(path: &Path) -> std::io::Result<FsKind> {
    let _ = path;
    Ok(FsKind {
        family: FsFamily::Local,
        name: "unknown".into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_filesystem_type_is_classified_as_its_family() {
        use FsFamily::*;
        const MNT_LOCAL: u32 = 0x1000;
        let table = [
            (FsKind::from_name("nfs"), Nfs),
            (from_linux_magic(0x6969), Nfs),
            (FsKind::from_name("smbfs"), Smb),
            (FsKind::from_name("cifs"), Smb),
            (from_linux_magic(0xFF534D42), Smb),
            (from_linux_magic(0xFE534D42), Smb),
            (FsKind::from_name("osxfuse"), Fuse),
            (FsKind::from_name("macfuse"), Fuse),
            (FsKind::from_name("fuse.shfs"), Fuse),
            (from_linux_magic(0x65735546), Fuse),
            (FsKind::from_name("afpfs"), OtherNetwork),
            (from_linux_magic(0x00C36400), OtherNetwork),
            (from_apple("apfs", MNT_LOCAL), Local),
            (from_linux_magic(0xEF53), Local),
            (from_linux_magic(0x58465342), Local),
            (from_apple("somethingnew", 0), OtherNetwork),
        ];
        for (found, family) in table {
            assert_eq!(found.family, family, "{}", found.name);
            assert_eq!(found.is_local(), family == Local);
        }
        let unknown = from_linux_magic(0x1234);
        assert_eq!(unknown.family, Local);
        assert_eq!(unknown.name, "0x1234");
        assert_eq!(FsKind::from_name("NFS4").family, Nfs);
        assert_eq!(FsKind::from_name("FUSE.x").name, "FUSE.x");
    }

    #[test]
    fn the_folder_these_tests_run_in_is_on_a_local_disk() {
        let dir = tempfile::tempdir().unwrap();
        assert!(fs_kind(dir.path()).unwrap().is_local());
    }
}
