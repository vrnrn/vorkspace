//! Newline-delimited JSON for the local app and visual bridges.
use serde::{de::DeserializeOwned, Serialize};
use std::io::{BufRead, BufReader, BufWriter, Read, Write};

/// Each connection carries one request and one reply. Drop the wire buffer
/// before handling the request, which can wait on the desktop for a minute.
pub(crate) fn read<T: DeserializeOwned>(
    stream: impl Read,
    limit: usize,
    invalid: &str,
) -> Result<T, String> {
    let mut bytes = Vec::new();
    BufReader::new(stream.take(limit as u64 + 1))
        .read_until(b'\n', &mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > limit || bytes.last() != Some(&b'\n') {
        return Err(invalid.to_owned());
    }
    serde_json::from_slice(&bytes).map_err(|_| invalid.to_owned())
}

/// Writing JSON directly to a socket or pipe issues a write for almost every
/// key, quote and separator. Batch those pieces without copying a whole reply.
pub(crate) fn write(out: &mut impl Write, value: &impl Serialize) -> Result<(), String> {
    let mut out = BufWriter::new(out);
    serde_json::to_writer(&mut out, value).map_err(|e| e.to_string())?;
    out.write_all(b"\n")
        .and_then(|_| out.flush())
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    #[derive(Default)]
    struct Output {
        bytes: Vec<u8>,
        writes: usize,
        flushed: bool,
    }

    impl Write for Output {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.writes += 1;
            self.bytes.extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            self.flushed = true;
            Ok(())
        }
    }

    #[test]
    fn multi_part_reply_is_batched_and_only_a_complete_frame_is_accepted() {
        let rows: Vec<_> = (0..100)
            .map(|id| json!({"id":id, "text":"α\nβ".repeat(48)}))
            .collect();
        let value = json!({"ok":true, "result":rows});
        let mut out = Output::default();
        write(&mut out, &value).unwrap();
        assert!(out.flushed);
        assert!(
            out.writes < 16,
            "small writes leaked through: {}",
            out.writes
        );
        let bytes = out.bytes.as_slice();
        let len = bytes.len();
        assert_eq!(read::<Value>(bytes, len, "reply").unwrap(), value);
        assert!(read::<Value>(bytes, len - 1, "reply").is_err());
        // A disconnect can leave valid JSON without its closing newline.
        assert!(read::<Value>(&bytes[..len - 1], len, "reply").is_err());
        assert!(read::<Value>(b"bad\n".as_slice(), len, "reply").is_err());
    }
}
