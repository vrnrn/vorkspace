//! The far end of an SSH connection. It starts this Mac's runner if needed and
//! passes frames between it and standard input and output. SSH has already
//! authenticated the person, and the runner still checks that the relay is the
//! same user and the same executable.
use super::*;
use std::{
    fs::File,
    io::{self, Write},
    os::fd::AsFd,
    sync::atomic::AtomicUsize,
};

/// Follows anything a login script printed first.
pub(super) const READY: &[u8; 12] = b"\0vorkspace\x01\n";
/// Answers the feed rather than one question.
pub(super) const FEED: u64 = 0;
const QUESTIONS: usize = 16;

#[derive(Serialize, Deserialize)]
pub(super) struct Question {
    pub id: u64,
    pub query: Query,
}

/// The linker's own identifier for this executable. Both ends exchange Rust
/// types directly, so they must be the same build.
pub(super) fn build() -> String {
    // <mach-o/loader.h>: eight words of header, then the load commands.
    const HEADER: usize = 32;
    const COMMANDS: usize = 4;
    const LC_UUID: u32 = 0x1b;
    unsafe extern "C" {
        fn _dyld_get_image_header(index: u32) -> *const u32;
    }
    // Image 0 is always this executable, mapped for the life of the process.
    unsafe {
        let header = _dyld_get_image_header(0);
        let mut command = header.byte_add(HEADER);
        for _ in 0..header.add(COMMANDS).read() {
            if command.read() == LC_UUID {
                let id = command.add(2).cast::<[u8; 16]>().read();
                return format!("{:032x}", u128::from_be_bytes(id));
            }
            command = command.byte_add(command.add(1).read() as usize);
        }
    }
    String::new()
}

pub(super) fn frame(id: u64, body: &[u8]) -> Result<Vec<u8>, String> {
    let size = u32::try_from(body.len() + 8).map_err(failure)?;
    let mut frame = Vec::with_capacity(body.len() + 12);
    frame.extend(size.to_be_bytes());
    frame.extend(id.to_be_bytes());
    frame.extend(body);
    Ok(frame)
}

/// Serve one window until either side ends.
pub fn relay(asked: &str, database: &Path) -> Result<(), String> {
    let standard = |fd: std::os::fd::BorrowedFd| fd.try_clone_to_owned().map(File::from);
    let input = standard(io::stdin().as_fd()).map_err(failure)?;
    let output = standard(io::stdout().as_fd()).map_err(failure)?;
    let opened = open(asked, database);
    (&output).write_all(READY).map_err(failure)?;
    write(
        &output,
        &opened.as_ref().map(|_| ()).map_err(String::as_str),
    )?;
    // The window shows the reason. Exiting cleanly marks it as final.
    let Ok((endpoint, feed)) = opened else {
        return Ok(());
    };
    let output = Arc::new(Mutex::new(output));
    let hang_up = feed.try_clone().map_err(failure)?;
    let answers = output.clone();
    std::thread::spawn(move || {
        questions(input, &endpoint, answers);
        let _ = hang_up.shutdown(Shutdown::Both);
    });
    while let Ok(change) = wire::read_bytes(&feed) {
        send(&output, FEED, &change)?;
    }
    Ok(())
}

fn open(asked: &str, database: &Path) -> Result<(Endpoint, UnixStream), String> {
    if asked != build() {
        return Err("That Mac has a different build of Vorkspace. Install the same one.".into());
    }
    if !database.exists() {
        return Err("Vorkspace has no data on that Mac yet. Open it there once.".into());
    }
    let endpoint = Endpoint::for_database(database)?;
    let socket = endpoint.start_if_needed()?;
    write(&socket, &Request::Watch)?;
    read::<Result<(), String>>(&socket)??;
    socket.set_read_timeout(None).map_err(failure)?;
    Ok((endpoint, socket))
}

fn send(output: &Mutex<File>, id: u64, body: &[u8]) -> Result<(), String> {
    let frame = frame(id, body)?;
    let mut output = output.lock().unwrap_or_else(|e| e.into_inner());
    output.write_all(&frame).map_err(failure)
}

fn questions(input: File, endpoint: &Endpoint, output: Arc<Mutex<File>>) {
    let waiting = Arc::new(AtomicUsize::new(0));
    while let Ok(Question { id, query }) = read(&input) {
        let (endpoint, output, waiting) = (endpoint.clone(), output.clone(), waiting.clone());
        let busy = waiting.fetch_add(1, Ordering::AcqRel) >= QUESTIONS;
        std::thread::spawn(move || {
            let answer = if busy {
                Err("That Mac is busy. Try again.".into())
            } else {
                ask(&endpoint, query)
            };
            waiting.fetch_sub(1, Ordering::AcqRel);
            let body = answer.or_else(|error| serde_json::to_vec(&Err::<(), _>(error)));
            if let Ok(body) = body {
                let _ = send(&output, id, &body);
            }
        });
    }
}

/// The reply passes through undecoded.
fn ask(endpoint: &Endpoint, query: Query) -> Result<Vec<u8>, String> {
    let socket = endpoint
        .connect()?
        .ok_or("Vorkspace stopped on that Mac. Try again.")?;
    socket
        .set_read_timeout(Some(Duration::from_secs(30)))
        .map_err(failure)?;
    write(&socket, &Request::Read(query))?;
    wire::read_bytes(&socket)
}
