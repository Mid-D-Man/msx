// core/msx-binary/src/frame.rs
// ============================================================================
// NOTICE: Full documentation for this file lives in docs/format-spec.md,
// section "Records and versioning", and docs/guide/binary-format.md, section
// "Versioning"
// ============================================================================
//! Record lengths of wire version 4.
//!
//! A def, element or layer effect is `[u8 tag] [u32 length] [body]`, and an
//! animation track is `[u32 length] [body]`. The writer patches the length
//! once the body is written. The reader hands each body only its own bytes,
//! skips the tail of a body it read in full, and skips a whole record whose
//! body holds a value it does not know. Versions 2 and 3 have no lengths.

use std::io;

use crate::decoder::{read_u32, read_u8};

/// Decode state for one file.
pub(crate) struct Frames {
    /// Records carry lengths (version 4 and later).
    pub framed: bool,
    /// One line per skipped record.
    pub skipped: Vec<String>,
}

impl Frames {
    pub fn new(version: u8) -> Self {
        Frames { framed: version >= 4, skipped: Vec::new() }
    }
}

/// The error for a value this reader does not know. Inside a record of
/// version 4 it skips that record; in versions 2 and 3 it fails the file.
pub(crate) fn unknown(msg: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, msg.into())
}

/// Writes a tagged record. `body` writes the tag first and then the body, as
/// the writers of versions 2 and 3 do; the length goes in after the tag.
pub(crate) fn write_tagged(out: &mut Vec<u8>, body: impl FnOnce(&mut Vec<u8>)) {
    let start = out.len();
    body(out);
    assert!(out.len() > start, "a record writes at least its tag");
    let len = record_len(out.len() - start - 1);
    out.splice(start + 1..start + 1, len.to_le_bytes());
}

/// Writes an untagged record, the length and then what `body` writes.
pub(crate) fn write_untagged(out: &mut Vec<u8>, body: impl FnOnce(&mut Vec<u8>)) {
    let start = out.len();
    out.extend_from_slice(&[0; 4]);
    body(out);
    let len = record_len(out.len() - start - 4);
    out[start..start + 4].copy_from_slice(&len.to_le_bytes());
}

fn record_len(len: usize) -> u32 {
    u32::try_from(len).expect("an MSX record holds at most 4 GiB")
}

/// Reads a tagged record. `body` gets the tag and reads the rest. Returns
/// `None` for a record skipped because it holds a value this reader does not
/// know.
pub(crate) fn read_tagged<T>(
    data: &[u8],
    cursor: &mut usize,
    fr: &mut Frames,
    kind: &str,
    body: impl FnOnce(&[u8], &mut usize, u8, &mut Frames) -> io::Result<T>,
) -> io::Result<Option<T>> {
    let tag = read_u8(data, cursor)?;
    if !fr.framed {
        return body(data, cursor, tag, fr).map(Some);
    }
    let end = record_end(data, cursor)?;
    finish(data, cursor, end, fr, kind, |d, c, f| body(d, c, tag, f))
}

/// Reads an untagged record, as `read_tagged` does.
pub(crate) fn read_untagged<T>(
    data: &[u8],
    cursor: &mut usize,
    fr: &mut Frames,
    kind: &str,
    body: impl FnOnce(&[u8], &mut usize, &mut Frames) -> io::Result<T>,
) -> io::Result<Option<T>> {
    if !fr.framed {
        return body(data, cursor, fr).map(Some);
    }
    let end = record_end(data, cursor)?;
    finish(data, cursor, end, fr, kind, body)
}

fn record_end(data: &[u8], cursor: &mut usize) -> io::Result<usize> {
    let len = read_u32(data, cursor)? as usize;
    cursor
        .checked_add(len)
        .filter(|&end| end <= data.len())
        .ok_or_else(|| io::Error::new(io::ErrorKind::UnexpectedEof, "a record runs past the end of the data"))
}

fn finish<T>(
    data: &[u8],
    cursor: &mut usize,
    end: usize,
    fr: &mut Frames,
    kind: &str,
    body: impl FnOnce(&[u8], &mut usize, &mut Frames) -> io::Result<T>,
) -> io::Result<Option<T>> {
    // The body sees only its own bytes, so reading past the length fails as
    // a cut off record instead of reading the next one.
    match body(&data[..end], cursor, fr) {
        Ok(value) => {
            *cursor = end;
            Ok(Some(value))
        }
        Err(e) if e.kind() == io::ErrorKind::Unsupported => {
            fr.skipped.push(format!("skipped {kind}: {e}"));
            *cursor = end;
            Ok(None)
        }
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::encoder::write_u8;

    fn read_u8_body(d: &[u8], c: &mut usize, tag: u8, _: &mut Frames) -> io::Result<(u8, u8)> {
        Ok((tag, read_u8(d, c)?))
    }

    #[test]
    fn a_tagged_record_carries_its_length_after_the_tag() {
        let mut out = vec![9];
        write_tagged(&mut out, |o| { write_u8(o, 7); write_u8(o, 1); write_u8(o, 2); });
        assert_eq!(out, vec![9, 7, 2, 0, 0, 0, 1, 2]);
        let mut fr = Frames::new(4);
        let mut c = 1;
        assert_eq!(read_tagged(&out, &mut c, &mut fr, "a test", read_u8_body).unwrap(), Some((7, 1)));
        assert_eq!(c, out.len(), "the unread tail of the body is skipped");
    }

    #[test]
    fn an_untagged_record_carries_its_length_first() {
        let mut out = Vec::new();
        write_untagged(&mut out, |o| write_u8(o, 5));
        assert_eq!(out, vec![1, 0, 0, 0, 5]);
        let mut fr = Frames::new(4);
        let mut c = 0;
        let got = read_untagged(&out, &mut c, &mut fr, "a test", |d, c, _| read_u8(d, c)).unwrap();
        assert_eq!((got, c), (Some(5), 5));
    }

    #[test]
    fn an_unknown_value_skips_the_record_and_is_reported() {
        let mut out = Vec::new();
        write_tagged(&mut out, |o| { write_u8(o, 0x40); write_u8(o, 1); });
        write_u8(&mut out, 0xAA);
        let mut fr = Frames::new(4);
        let mut c = 0;
        let got: Option<()> = read_tagged(&out, &mut c, &mut fr, "an element", |_, _, tag, _| Err(unknown(format!("unknown tag 0x{tag:02x}")))).unwrap();
        assert!(got.is_none());
        assert_eq!(out[c], 0xAA, "the reader stands at the next record");
        assert_eq!(fr.skipped, vec!["skipped an element: unknown tag 0x40".to_string()]);
    }

    #[test]
    fn a_body_cannot_read_past_its_length() {
        let mut out = Vec::new();
        write_tagged(&mut out, |o| write_u8(o, 1));
        write_u8(&mut out, 0xAA);
        let mut fr = Frames::new(4);
        let err = read_tagged(&out, &mut 0, &mut fr, "a test", read_u8_body).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::UnexpectedEof);
    }

    #[test]
    fn a_length_past_the_data_is_an_error() {
        let out = vec![1, 200, 0, 0, 0, 1];
        let err = read_tagged(&out, &mut 0, &mut Frames::new(4), "a test", read_u8_body).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::UnexpectedEof);
    }

    #[test]
    fn versions_2_and_3_have_no_lengths_and_fail_on_unknown_values() {
        let out = vec![7, 1];
        let mut fr = Frames::new(3);
        let mut c = 0;
        assert_eq!(read_tagged(&out, &mut c, &mut fr, "a test", read_u8_body).unwrap(), Some((7, 1)));
        let err = read_tagged(&[0x40, 0], &mut 0, &mut fr, "a test", |_, _, _, _| -> io::Result<()> { Err(unknown("unknown")) }).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::Unsupported);
    }
}
