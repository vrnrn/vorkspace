//! Local, same-executable IPC. No user prompt or access credentials in argv or on disk.
use super::*;
use std::{
    ffi::OsStr,
    fs::{self, OpenOptions, TryLockError},
    io::{self, Read, Write},
    os::unix::{
        ffi::OsStrExt,
        fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
        io::AsRawFd,
    },
};

// Fail before either side sends application data if a rebuilt GUI meets
// a runner using a different protocol. There is only one supported format.
const PROTOCOL: &[u8; 4] = b"VKR3";

pub(super) fn accept(mut socket: &UnixStream) -> Result<Request, String> {
    socket.write_all(PROTOCOL).map_err(failure)?;
    let mut header = [0u8; 4];
    socket.read_exact(&mut header).map_err(failure)?;
    if &header != PROTOCOL {
        return Err("Incompatible Vorkspace client.".into());
    }
    read(socket)
}

impl Endpoint {
    pub fn for_database(path: &Path) -> Result<Self, String> {
        let database = path.canonicalize().map_err(failure)?;
        let file = fs::metadata(&database).map_err(failure)?;
        let uid = unsafe { libc::geteuid() };
        // sockaddr_un.sun_path is only 104 bytes on macOS. Use the file identity
        // so aliases of the same database resolve to the same listener.
        let dir = PathBuf::from(format!("/private/tmp/vorkspace-{uid}"));
        match fs::DirBuilder::new().mode(0o700).create(&dir) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(failure(e)),
        }
        let stat = fs::symlink_metadata(&dir).map_err(failure)?;
        if !stat.is_dir() || stat.uid() != uid || stat.mode() & 0o077 != 0 {
            return Err("Vorkspace needs a private runner directory.".into());
        }
        let socket = dir.join(format!("{:x}-{:x}.sock", file.dev(), file.ino()));
        Ok(Self {
            database,
            socket,
            accepting: Arc::new(AtomicBool::new(true)),
        })
    }

    pub(super) fn connect(&self) -> Result<Option<UnixStream>, String> {
        match UnixStream::connect(&self.socket) {
            Ok(mut stream) => {
                authenticate(&stream)?;
                let mut header = [0u8; 4];
                match stream.read_exact(&mut header) {
                    Ok(()) if &header == PROTOCOL => {
                        stream.write_all(PROTOCOL).map_err(failure)?;
                        Ok(Some(stream))
                    }
                    Ok(()) => {
                        Err("Incompatible Vorkspace runner. Let earlier work finish first.".into())
                    }
                    // No request bytes were sent. A listener that retired while
                    // accepting this socket cannot own the new work.
                    Err(e)
                        if matches!(
                            e.kind(),
                            io::ErrorKind::UnexpectedEof | io::ErrorKind::ConnectionReset
                        ) =>
                    {
                        Ok(None)
                    }
                    Err(e) => Err(failure(e)),
                }
            }
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
                ) =>
            {
                Ok(None)
            }
            Err(e) => Err(failure(e)),
        }
    }

    // A closed handshake and a retired helper can give the same socket error.
    // The service owns this lock until it exits, including while busy.
    pub(super) fn has_owner(&self) -> Result<bool, String> {
        let lock = match OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW)
            .open(self.socket.with_extension("lock"))
        {
            Ok(lock) => lock,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(error) => return Err(failure(error)),
        };
        match lock.try_lock_shared() {
            Ok(()) => Ok(false),
            Err(TryLockError::WouldBlock) => Ok(true),
            Err(TryLockError::Error(error)) => Err(failure(error)),
        }
    }
}

pub(super) fn authenticate(stream: &UnixStream) -> Result<(), String> {
    let fd = stream.as_raw_fd();
    let mut uid = 0;
    let mut gid = 0;
    let mut pid: libc::pid_t = 0;
    let mut size = size_of_val(&pid) as libc::socklen_t;
    let mut path = [0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    // The kernel supplies both peer credentials and the PID that connected.
    // Never accept a peer-supplied PID, database name, path or bearer secret.
    let valid = unsafe {
        libc::getpeereid(fd, &mut uid, &mut gid) == 0
            && uid == libc::geteuid()
            && libc::getsockopt(
                fd,
                libc::SOL_LOCAL,
                libc::LOCAL_PEERPID,
                (&raw mut pid).cast(),
                &mut size,
            ) == 0
            && size as usize == size_of_val(&pid)
            && pid > 0
            && libc::proc_pidpath(pid, path.as_mut_ptr().cast(), path.len() as u32) > 0
    };
    let end = path.iter().position(|b| *b == 0).unwrap_or(path.len());
    if !valid
        || Path::new(OsStr::from_bytes(&path[..end])) != std::env::current_exe().map_err(failure)?
    {
        return Err("The connected process is not this Vorkspace build.".into());
    }
    let timeout = Some(Duration::from_secs(5));
    stream.set_write_timeout(timeout).map_err(failure)?;
    stream.set_read_timeout(timeout).map_err(failure)
}

const MAX_FRAME: usize = 256 * 1024 * 1024;

pub(super) fn read<T: serde::de::DeserializeOwned>(mut socket: &UnixStream) -> Result<T, String> {
    let mut size = [0; 4];
    socket.read_exact(&mut size).map_err(failure)?;
    let len = u32::from_be_bytes(size) as usize;
    if len > MAX_FRAME {
        return Err("Runner message too large.".into());
    }
    let mut bytes = Vec::with_capacity(len.min(64 * 1024));
    socket
        .take(len as u64)
        .read_to_end(&mut bytes)
        .map_err(failure)?;
    if bytes.len() != len {
        return Err("Incomplete runner message.".into());
    }
    serde_json::from_slice(&bytes).map_err(failure)
}

pub(super) fn write(mut socket: &UnixStream, value: &impl Serialize) -> Result<(), String> {
    socket.write_all(&encode(value)?).map_err(failure)
}

pub(super) fn encode(value: &impl Serialize) -> Result<Vec<u8>, String> {
    let mut bytes = vec![0; 4];
    serde_json::to_writer(&mut bytes, value).map_err(failure)?;
    let n = bytes.len() - 4;
    if n > MAX_FRAME {
        return Err("Runner message too large.".into());
    }
    bytes[..4].copy_from_slice(&(n as u32).to_be_bytes());
    Ok(bytes)
}

pub(super) fn failure(error: impl std::fmt::Display) -> String {
    format!("Vorkspace runner: {error}")
}
