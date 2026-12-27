use std::ffi::{CStr, CString, OsStr};
use std::fs::{self, DirBuilder, File, Metadata, OpenOptions};
use std::io::{self, Read, Seek, Write};
use std::os::fd::AsRawFd;
use std::os::macos::fs::MetadataExt as MacMetadataExt;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use tokio::net::{UnixListener, UnixStream};

const SOCKET_NAME: &str = "desktop.sock";
type SocketId = [u8; 32];

fn endpoint_dir() -> io::Result<PathBuf> {
    let mut buffer = [0; libc::PATH_MAX as usize];
    // Darwin chooses this directory per user, independent of TMPDIR in either process.
    let size = unsafe {
        libc::confstr(
            libc::_CS_DARWIN_USER_TEMP_DIR,
            buffer.as_mut_ptr().cast(),
            buffer.len(),
        )
    };
    if size == 0 {
        return Err(io::Error::last_os_error());
    }
    let name = buffer
        .get(..size)
        .and_then(|bytes| CStr::from_bytes_with_nul(bytes).ok())
        .ok_or_else(|| io::Error::other("Invalid Darwin user temporary directory"))?;
    let dir = Path::new(OsStr::from_bytes(name.to_bytes()));
    if !dir.is_absolute() {
        return Err(io::Error::other("Invalid Darwin user temporary directory"));
    }
    check_directory(dir)?;
    Ok(dir.join("pm-browser-v1"))
}

fn check_directory(dir: &Path) -> io::Result<()> {
    let info = fs::symlink_metadata(dir)?;
    if !info.is_dir() || info.uid() != unsafe { libc::geteuid() } || info.mode() & 0o077 != 0 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "Browser IPC directory is not private",
        ));
    }
    Ok(())
}

fn process_path(pid: libc::pid_t) -> io::Result<PathBuf> {
    let mut buffer = [0; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    // proc_pidpath writes at most buffer.len() bytes and returns the path length.
    let size = unsafe { libc::proc_pidpath(pid, buffer.as_mut_ptr().cast(), buffer.len() as u32) };
    if size <= 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(PathBuf::from(OsStr::from_bytes(&buffer[..size as usize])))
}

fn verify_peer(stream: &UnixStream, executable: &Path) -> io::Result<()> {
    let fd = stream.as_raw_fd();
    let (mut user, mut group) = (0, 0);
    // The connected socket supplies the effective user at connect/listen time.
    if unsafe { libc::getpeereid(fd, &mut user, &mut group) } != 0 {
        return Err(io::Error::last_os_error());
    }
    if user != unsafe { libc::geteuid() } {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "Browser IPC peer has a different user",
        ));
    }

    let mut pid: libc::pid_t = 0;
    let mut size = size_of::<libc::pid_t>() as libc::socklen_t;
    // The kernel writes the peer's process ID to the correctly sized output buffer.
    if unsafe {
        libc::getsockopt(
            fd,
            libc::SOL_LOCAL,
            libc::LOCAL_PEERPID,
            (&mut pid as *mut libc::pid_t).cast(),
            &mut size,
        )
    } != 0
    {
        return Err(io::Error::last_os_error());
    }
    if size as usize != size_of::<libc::pid_t>() || pid <= 0 || process_path(pid)? != executable {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "Browser IPC peer has a different executable",
        ));
    }
    Ok(())
}

fn inode(info: &Metadata) -> SocketId {
    let mut id = [0; 32];
    id[..8].copy_from_slice(&info.dev().to_ne_bytes());
    id[8..16].copy_from_slice(&info.ino().to_ne_bytes());
    // Include creation time so an unrelated socket with a reused inode is preserved.
    id[16..24].copy_from_slice(&info.st_birthtime().to_ne_bytes());
    id[24..].copy_from_slice(&info.st_birthtime_nsec().to_ne_bytes());
    id
}

struct SocketEntry {
    path: PathBuf,
    id: SocketId,
}

impl SocketEntry {
    fn identity(path: &Path) -> io::Result<SocketId> {
        let info = fs::symlink_metadata(path)?;
        if !info.file_type().is_socket() || info.uid() != unsafe { libc::geteuid() } {
            return Err(io::Error::new(
                io::ErrorKind::AddrInUse,
                "Browser IPC path is occupied",
            ));
        }
        Ok(inode(&info))
    }

    fn publish(&mut self, socket: PathBuf) -> io::Result<()> {
        let from = CString::new(self.path.as_os_str().as_bytes())?;
        let to = CString::new(socket.as_os_str().as_bytes())?;
        // A normal rename could overwrite an entry created since checking the path.
        if unsafe { libc::renamex_np(from.as_ptr(), to.as_ptr(), libc::RENAME_EXCL) } != 0 {
            return Err(io::Error::last_os_error());
        }
        self.path = socket;
        Ok(())
    }
}

impl Drop for SocketEntry {
    fn drop(&mut self) {
        if fs::symlink_metadata(&self.path)
            .is_ok_and(|info| info.file_type().is_socket() && inode(&info) == self.id)
        {
            let _ = fs::remove_file(&self.path);
        }
    }
}

pub(in crate::browser) struct Listener {
    server: UnixListener,
    executable: PathBuf,
    // Drop removes the socket while the per-user endpoint is still locked.
    _socket: SocketEntry,
    _lock: File,
}

impl Listener {
    pub(in crate::browser) async fn bind() -> io::Result<Self> {
        Self::bind_at(&endpoint_dir()?)
    }

    fn bind_at(dir: &Path) -> io::Result<Self> {
        let executable = process_path(unsafe { libc::getpid() })?;
        match DirBuilder::new().mode(0o700).create(dir) {
            Ok(()) => (),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => (),
            Err(error) => return Err(error),
        }
        check_directory(dir)?;
        let mut lock = OpenOptions::new()
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(dir.join("listener.lock"))?;
        let info = lock.metadata()?;
        if !info.is_file()
            || info.nlink() != 1
            || info.uid() != unsafe { libc::geteuid() }
            || info.mode() & 0o077 != 0
        {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "Invalid browser IPC lock file",
            ));
        }
        lock.try_lock().map_err(|error| match error {
            fs::TryLockError::WouldBlock => io::Error::new(
                io::ErrorKind::AddrInUse,
                "Browser IPC listener already active",
            ),
            fs::TryLockError::Error(error) => error,
        })?;

        let path = dir.join(SOCKET_NAME);
        match SocketEntry::identity(&path) {
            Ok(previous_id) => {
                // Verify the identity from the prior bind before removing a stale socket.
                let mut id = SocketId::default();
                let owned = lock.read_exact(&mut id).is_ok() && id == previous_id;
                if !owned {
                    return Err(io::Error::new(
                        io::ErrorKind::AddrInUse,
                        "Browser IPC path is occupied",
                    ));
                }
                drop(SocketEntry {
                    path: path.clone(),
                    id: previous_id,
                });
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => (),
            Err(error) => return Err(error),
        }

        let suffix = uuid::Uuid::new_v4().simple().to_string();
        let staged = dir.join(&suffix[..16]);
        let server = UnixListener::bind(&staged)?;
        let mut socket = SocketEntry {
            id: SocketEntry::identity(&staged)?,
            path: staged,
        };
        // Record ownership before publishing, so a crashed listener can be replaced safely.
        lock.rewind()?;
        lock.write_all(&socket.id)?;
        socket.publish(path)?;
        Ok(Self {
            server,
            executable,
            _socket: socket,
            _lock: lock,
        })
    }

    pub(in crate::browser) async fn accept(&mut self) -> io::Result<UnixStream> {
        let (stream, _) = self.server.accept().await?;
        verify_peer(&stream, &self.executable)?;
        Ok(stream)
    }
}

pub(in crate::browser) async fn connect() -> io::Result<UnixStream> {
    connect_at(&endpoint_dir()?).await
}

async fn connect_at(dir: &Path) -> io::Result<UnixStream> {
    check_directory(dir)?;
    let executable = process_path(unsafe { libc::getpid() })?;
    let stream = UnixStream::connect(dir.join(SOCKET_NAME)).await?;
    verify_peer(&stream, &executable)?;
    Ok(stream)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[tokio::test]
    async fn private_listener_can_round_trip_and_rebind() {
        let home = tempfile::tempdir_in("/tmp").unwrap();
        let dir = home.path().join("ipc");
        let mut listener = Listener::bind_at(&dir).unwrap();
        assert!(Listener::bind_at(&dir).is_err());
        let (client, server) = tokio::time::timeout(Duration::from_secs(2), async {
            tokio::join!(connect_at(&dir), listener.accept())
        })
        .await
        .unwrap();
        let (mut client, mut server) = (client.unwrap(), server.unwrap());
        client.write_all(b"hello").await.unwrap();
        let mut bytes = [0; 5];
        server.read_exact(&mut bytes).await.unwrap();
        assert_eq!(&bytes, b"hello");
        assert!(verify_peer(&client, Path::new("/other-executable")).is_err());
        drop(listener);
        assert!(!dir.join(SOCKET_NAME).exists());
        Listener::bind_at(&dir).unwrap();
    }

    #[tokio::test]
    async fn foreign_socket_and_file_are_preserved() {
        let home = tempfile::tempdir_in("/tmp").unwrap();
        let dir = home.path().join("ipc");
        DirBuilder::new().mode(0o700).create(&dir).unwrap();
        let path = dir.join(SOCKET_NAME);
        let socket = UnixListener::bind(&path).unwrap();
        assert!(Listener::bind_at(&dir).is_err());
        assert!(fs::symlink_metadata(&path).unwrap().file_type().is_socket());
        drop(socket);
        fs::remove_file(&path).unwrap();
        fs::write(&path, b"keep me").unwrap();
        assert!(Listener::bind_at(&dir).is_err());
        assert_eq!(fs::read(path).unwrap(), b"keep me");
    }

    #[tokio::test]
    async fn stale_owned_socket_is_replaced() {
        let home = tempfile::tempdir_in("/tmp").unwrap();
        let dir = home.path().join("ipc");
        let Listener {
            server,
            _socket: mut socket,
            _lock: lock,
            ..
        } = Listener::bind_at(&dir).unwrap();
        // Model termination after publication, leaving the socket node and ownership record.
        let path = std::mem::take(&mut socket.path);
        drop(server);
        drop(lock);
        assert!(path.exists());
        Listener::bind_at(&dir).unwrap();
    }

    #[tokio::test]
    async fn stop_listener_during_pairing_then_enable_again() {
        let home = tempfile::tempdir_in("/tmp").unwrap();
        let dir = home.path().join("ipc");
        for _ in 0..2 {
            let listener = Listener::bind_at(&dir).unwrap();
            let client = connect_at(&dir).await.unwrap();
            crate::browser::tests::stop_during_pairing(listener, client).await;
        }
    }
}
