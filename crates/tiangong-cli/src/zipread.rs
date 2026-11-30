// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

//! A minimal read-only ZIP central-directory reader.
//!
//! `hash --part` must name a package part and digest its uncompressed bytes.
//! The format crates read packages internally, but none of them exposes one
//! part's bytes, and reaching into a `zip` archive from this crate would mean a
//! new third-party dependency. This module therefore reads the end-of-central-
//! directory record, the central directory and one local header — the minimum
//! needed to extract a named entry — and hands deflated data to
//! [`crate::inflate`].
//!
//! Only the ordinary non-ZIP64 layout is supported. An archive that declares a
//! ZIP64 record, an encrypted entry or an unusual compression method is reported
//! with a clear error instead of being misread.

use std::fmt;

use crate::inflate::inflate;

const END_SIGNATURE: u32 = 0x0605_4b50;
const CENTRAL_SIGNATURE: u32 = 0x0201_4b50;
const LOCAL_SIGNATURE: u32 = 0x0403_4b50;
const END_MIN_LEN: usize = 22;
const CENTRAL_MIN_LEN: usize = 46;
const LOCAL_MIN_LEN: usize = 30;
/// An end record plus its maximum comment, searched from the end of the file.
const END_SEARCH_LIMIT: usize = END_MIN_LEN + 0xffff;
const ZIP64_MARKER_16: u16 = 0xffff;
const ZIP64_MARKER_32: u32 = 0xffff_ffff;

/// Why a ZIP archive could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ZipError {
    message: String,
}

impl ZipError {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl fmt::Display for ZipError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

/// One central-directory entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ZipEntry {
    name: String,
    method: u16,
    compressed_size: usize,
    uncompressed_size: usize,
    local_offset: usize,
}

impl ZipEntry {
    /// Returns the entry name exactly as it is stored.
    pub(crate) fn name(&self) -> &str {
        &self.name
    }

    /// Returns the compression method as prose: `stored` or `deflated`.
    pub(crate) fn compression(&self) -> &'static str {
        match self.method {
            0 => "stored",
            8 => "deflated",
            _ => "unsupported",
        }
    }
}

/// Lists every entry of the archive in central-directory order.
pub(crate) fn entries(bytes: &[u8]) -> Result<Vec<ZipEntry>, ZipError> {
    let end = find_end_record(bytes)?;
    let count = usize::from(read_u16(bytes, end + 10)?);
    let directory_offset = read_u32(bytes, end + 16)?;
    if count == usize::from(ZIP64_MARKER_16) || directory_offset == ZIP64_MARKER_32 {
        return Err(ZipError::new(
            "the archive uses ZIP64 records, which this reader does not support",
        ));
    }
    let mut offset = directory_offset as usize;
    let mut entries = Vec::with_capacity(count);
    for _ in 0..count {
        let header = read_slice(bytes, offset, CENTRAL_MIN_LEN)?;
        if read_u32(header, 0)? != CENTRAL_SIGNATURE {
            return Err(ZipError::new(format!(
                "the central directory entry at offset {offset} has no signature"
            )));
        }
        let flags = read_u16(header, 8)?;
        if flags & 0x0001 != 0 {
            return Err(ZipError::new(
                "the archive contains an encrypted entry, which cannot be digested",
            ));
        }
        let method = read_u16(header, 10)?;
        let compressed_size = read_u32(header, 20)?;
        let uncompressed_size = read_u32(header, 24)?;
        let name_length = usize::from(read_u16(header, 28)?);
        let extra_length = usize::from(read_u16(header, 30)?);
        let comment_length = usize::from(read_u16(header, 32)?);
        let local_offset = read_u32(header, 42)?;
        if compressed_size == ZIP64_MARKER_32 || uncompressed_size == ZIP64_MARKER_32 {
            return Err(ZipError::new(
                "an entry declares a ZIP64 size, which this reader does not support",
            ));
        }
        let name_bytes = read_slice(bytes, offset + CENTRAL_MIN_LEN, name_length)?;
        let name = std::str::from_utf8(name_bytes)
            .map_err(|_| ZipError::new("an entry name is not valid UTF-8"))?
            .to_owned();
        entries.push(ZipEntry {
            name,
            method,
            compressed_size: compressed_size as usize,
            uncompressed_size: uncompressed_size as usize,
            local_offset: local_offset as usize,
        });
        offset = offset
            .saturating_add(CENTRAL_MIN_LEN)
            .saturating_add(name_length)
            .saturating_add(extra_length)
            .saturating_add(comment_length);
    }
    Ok(entries)
}

/// Returns the uncompressed bytes of one entry.
pub(crate) fn read_entry(bytes: &[u8], entry: &ZipEntry) -> Result<Vec<u8>, ZipError> {
    let header = read_slice(bytes, entry.local_offset, LOCAL_MIN_LEN)?;
    if read_u32(header, 0)? != LOCAL_SIGNATURE {
        return Err(ZipError::new(format!(
            "the local header of `{}` has no signature",
            entry.name
        )));
    }
    let flags = read_u16(header, 6)?;
    if flags & 0x0001 != 0 {
        return Err(ZipError::new(format!(
            "the entry `{}` is encrypted",
            entry.name
        )));
    }
    let name_length = usize::from(read_u16(header, 26)?);
    let extra_length = usize::from(read_u16(header, 28)?);
    let data_offset = entry
        .local_offset
        .saturating_add(LOCAL_MIN_LEN)
        .saturating_add(name_length)
        .saturating_add(extra_length);
    let data = read_slice(bytes, data_offset, entry.compressed_size)?;
    let raw = match entry.method {
        0 => data.to_vec(),
        8 => inflate(data, entry.uncompressed_size)
            .map_err(|error| ZipError::new(format!("`{}`: {error}", entry.name)))?,
        other => {
            return Err(ZipError::new(format!(
                "the entry `{}` uses compression method {other}, which this reader does not support",
                entry.name
            )));
        }
    };
    if raw.len() != entry.uncompressed_size {
        return Err(ZipError::new(format!(
            "the entry `{}` decodes to {} bytes but the directory declares {}",
            entry.name,
            raw.len(),
            entry.uncompressed_size
        )));
    }
    Ok(raw)
}

/// Locates the end-of-central-directory record.
fn find_end_record(bytes: &[u8]) -> Result<usize, ZipError> {
    if bytes.len() < END_MIN_LEN {
        return Err(ZipError::new("the file is too short to be a ZIP archive"));
    }
    let first = bytes.len().saturating_sub(END_SEARCH_LIMIT);
    let last = bytes.len() - END_MIN_LEN;
    for offset in (first..=last).rev() {
        if read_u32(bytes, offset)? == END_SIGNATURE {
            let comment_length = usize::from(read_u16(bytes, offset + 20)?);
            if offset
                .saturating_add(END_MIN_LEN)
                .saturating_add(comment_length)
                == bytes.len()
            {
                return Ok(offset);
            }
        }
    }
    Err(ZipError::new(
        "the file has no end-of-central-directory record, so it is not a ZIP archive",
    ))
}

fn read_slice(bytes: &[u8], offset: usize, length: usize) -> Result<&[u8], ZipError> {
    bytes
        .get(offset..offset.saturating_add(length))
        .ok_or_else(|| {
            ZipError::new(format!(
                "the archive ends at offset {offset}, inside a record"
            ))
        })
}

fn read_u16(bytes: &[u8], offset: usize) -> Result<u16, ZipError> {
    let slice = read_slice(bytes, offset, 2)?;
    Ok(u16::from_le_bytes([slice[0], slice[1]]))
}

fn read_u32(bytes: &[u8], offset: usize) -> Result<u32, ZipError> {
    let slice = read_slice(bytes, offset, 4)?;
    Ok(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_non_zip_file_is_rejected() {
        let error =
            entries(b"this is not a zip archive at all, not even close").expect_err("rejected");
        assert!(error.to_string().contains("end-of-central-directory"));
    }

    #[test]
    fn a_short_file_is_rejected() {
        assert!(entries(b"PK").is_err());
    }
}
