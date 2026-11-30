// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

//! A raw DEFLATE (RFC 1951) decoder.
//!
//! The `hash --part` command needs the uncompressed bytes of one ZIP entry, and
//! the workspace has no direct DEFLATE dependency the CLI could reuse: `zip`
//! belongs to the format crates, not to this one, and adding a third-party
//! dependency is out of scope. This module therefore implements the decoder the
//! feature needs — stored, fixed-Huffman and dynamic-Huffman blocks — with
//! standard-library code only.
//!
//! The decoder is deliberately strict on input: over-subscribed Huffman codes,
//! truncated streams, impossible distances and an output longer than the size
//! the ZIP directory declares are all errors, never a panic. A wrong digest is
//! therefore not silently possible: either the entry decodes exactly, or the
//! command reports why it did not.

use std::fmt;

/// Why a DEFLATE stream could not be decoded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct InflateError {
    message: String,
}

impl InflateError {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl fmt::Display for InflateError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

/// Length bases for the literal/length code 257..=285.
const LENGTH_BASES: [u16; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131,
    163, 195, 227, 258,
];

/// Extra bits carried by the literal/length code 257..=285.
const LENGTH_EXTRA: [u8; 29] = [
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
];

/// Distance bases for the distance code 0..=29.
const DISTANCE_BASES: [u16; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
    2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
];

/// Extra bits carried by the distance code 0..=29.
const DISTANCE_EXTRA: [u8; 30] = [
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13,
    13,
];

/// Order in which the code-length code lengths are stored.
const CODE_LENGTH_ORDER: [usize; 19] = [
    16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
];

/// Decodes one raw DEFLATE stream.
///
/// `declared_size` is the uncompressed size from the ZIP central directory. It
/// is a hard cap: a stream that would produce more bytes is rejected, and the
/// caller compares the returned length against it, so a short stream is caught
/// as well.
pub(crate) fn inflate(data: &[u8], declared_size: usize) -> Result<Vec<u8>, InflateError> {
    let mut reader = BitReader { data, position: 0 };
    let mut output = Vec::with_capacity(declared_size);
    loop {
        let last_block = reader.bits(1)? == 1;
        match reader.bits(2)? {
            0 => stored_block(&mut reader, &mut output, declared_size)?,
            1 => {
                let (literal, distance) = fixed_tables()?;
                huffman_block(&mut reader, &mut output, &literal, &distance, declared_size)?;
            }
            2 => {
                let (literal, distance) = dynamic_tables(&mut reader)?;
                huffman_block(&mut reader, &mut output, &literal, &distance, declared_size)?;
            }
            _ => {
                return Err(InflateError::new(
                    "the deflate stream uses the reserved block type 3",
                ));
            }
        }
        if last_block {
            return Ok(output);
        }
    }
}

/// Appends one byte unless the declared output size is already reached.
fn push(output: &mut Vec<u8>, byte: u8, limit: usize) -> Result<(), InflateError> {
    if output.len() >= limit {
        return Err(InflateError::new(
            "the deflate stream is longer than the uncompressed size the ZIP directory declares",
        ));
    }
    output.push(byte);
    Ok(())
}

/// Decodes one stored (uncompressed) block.
fn stored_block(
    reader: &mut BitReader<'_>,
    output: &mut Vec<u8>,
    limit: usize,
) -> Result<(), InflateError> {
    reader.align_to_byte();
    let length = reader.bits(16)?;
    let complement = reader.bits(16)?;
    if length != (!complement & 0xffff) {
        return Err(InflateError::new(
            "a stored deflate block declares a length that does not match its complement",
        ));
    }
    let bytes = reader.take_bytes(length as usize)?;
    for &byte in bytes {
        push(output, byte, limit)?;
    }
    Ok(())
}

/// Decodes one fixed-Huffman block.
fn fixed_tables() -> Result<(Huffman, Huffman), InflateError> {
    let mut literal_lengths = [0u8; 288];
    for (symbol, length) in literal_lengths.iter_mut().enumerate() {
        *length = match symbol {
            0..=143 => 8,
            144..=255 => 9,
            256..=279 => 7,
            _ => 8,
        };
    }
    let distance_lengths = [5u8; 30];
    Ok((
        Huffman::from_lengths(&literal_lengths)?,
        Huffman::from_lengths(&distance_lengths)?,
    ))
}

/// Reads the code-length code and both dynamic trees of one block.
fn dynamic_tables(reader: &mut BitReader<'_>) -> Result<(Huffman, Huffman), InflateError> {
    let literal_count = reader.bits(5)? as usize + 257;
    let distance_count = reader.bits(5)? as usize + 1;
    let code_length_count = reader.bits(4)? as usize + 4;
    let mut code_lengths = [0u8; 19];
    for &slot in CODE_LENGTH_ORDER.iter().take(code_length_count) {
        code_lengths[slot] = reader.bits(3)? as u8;
    }
    let code_length_code = Huffman::from_lengths(&code_lengths)?;

    let total = literal_count + distance_count;
    if total > 286 + 30 {
        return Err(InflateError::new(
            "a dynamic deflate block declares more codes than the format allows",
        ));
    }
    let mut lengths = vec![0u8; total];
    let mut index = 0;
    while index < total {
        match code_length_code.decode(reader)? {
            symbol @ 0..=15 => {
                lengths[index] = symbol as u8;
                index += 1;
            }
            16 => {
                if index == 0 {
                    return Err(InflateError::new(
                        "a dynamic deflate block repeats a code length before any is set",
                    ));
                }
                let previous = lengths[index - 1];
                let repeat = reader.bits(2)? as usize + 3;
                fill_lengths(&mut lengths, index, repeat, previous)?;
                index += repeat;
            }
            17 => {
                let repeat = reader.bits(3)? as usize + 3;
                fill_lengths(&mut lengths, index, repeat, 0)?;
                index += repeat;
            }
            18 => {
                let repeat = reader.bits(7)? as usize + 11;
                fill_lengths(&mut lengths, index, repeat, 0)?;
                index += repeat;
            }
            other => {
                return Err(InflateError::new(format!(
                    "a dynamic deflate block uses the invalid code-length symbol {other}"
                )));
            }
        }
    }
    Ok((
        Huffman::from_lengths(&lengths[..literal_count])?,
        Huffman::from_lengths(&lengths[literal_count..])?,
    ))
}

/// Writes `count` copies of `value`, rejecting a run past the declared count.
fn fill_lengths(
    lengths: &mut [u8],
    start: usize,
    count: usize,
    value: u8,
) -> Result<(), InflateError> {
    let end = start.saturating_add(count);
    if end > lengths.len() {
        return Err(InflateError::new(
            "a dynamic deflate block runs past its declared code count",
        ));
    }
    for slot in &mut lengths[start..end] {
        *slot = value;
    }
    Ok(())
}

/// Decodes literals and matches until the end-of-block symbol.
fn huffman_block(
    reader: &mut BitReader<'_>,
    output: &mut Vec<u8>,
    literal: &Huffman,
    distance: &Huffman,
    limit: usize,
) -> Result<(), InflateError> {
    loop {
        match literal.decode(reader)? {
            symbol @ 0..=255 => push(output, symbol as u8, limit)?,
            256 => return Ok(()),
            symbol @ 257..=285 => {
                let index = usize::from(symbol - 257);
                let length = usize::from(LENGTH_BASES[index])
                    + reader.bits(u32::from(LENGTH_EXTRA[index]))? as usize;
                let distance_symbol = usize::from(distance.decode(reader)?);
                let Some(&base) = DISTANCE_BASES.get(distance_symbol) else {
                    return Err(InflateError::new(format!(
                        "a deflate block uses the invalid distance symbol {distance_symbol}"
                    )));
                };
                let distance = usize::from(base)
                    + reader.bits(u32::from(DISTANCE_EXTRA[distance_symbol]))? as usize;
                if distance > output.len() {
                    return Err(InflateError::new(
                        "a deflate block references data before the start of the output",
                    ));
                }
                for _ in 0..length {
                    let byte = output[output.len() - distance];
                    push(output, byte, limit)?;
                }
            }
            other => {
                return Err(InflateError::new(format!(
                    "a deflate block uses the invalid literal/length symbol {other}"
                )));
            }
        }
    }
}

/// A least-significant-bit-first bit reader over the compressed bytes.
struct BitReader<'a> {
    data: &'a [u8],
    position: usize,
}

impl<'a> BitReader<'a> {
    /// Reads `count` bits, least significant bit first.
    fn bits(&mut self, count: u32) -> Result<u32, InflateError> {
        let mut value = 0u32;
        let mut read = 0u32;
        while read < count {
            let byte_index = self.position / 8;
            let Some(&byte) = self.data.get(byte_index) else {
                return Err(InflateError::new(
                    "the deflate stream ends before its final block",
                ));
            };
            let offset = (self.position % 8) as u32;
            let available = 8 - offset;
            let take = available.min(count - read);
            let mask = (1u32 << take) - 1;
            value |= ((u32::from(byte) >> offset) & mask) << read;
            self.position += take as usize;
            read += take;
        }
        Ok(value)
    }

    /// Drops the remaining bits of the current byte.
    fn align_to_byte(&mut self) {
        let remainder = self.position % 8;
        if remainder != 0 {
            self.position += 8 - remainder;
        }
    }

    /// Takes `count` whole bytes; the caller has aligned to a byte first.
    fn take_bytes(&mut self, count: usize) -> Result<&'a [u8], InflateError> {
        let start = self.position / 8;
        let end = start.saturating_add(count);
        let slice = self
            .data
            .get(start..end)
            .ok_or_else(|| InflateError::new("the deflate stream ends inside a stored block"))?;
        self.position = end.saturating_mul(8);
        Ok(slice)
    }
}

/// A canonical Huffman decoding table.
struct Huffman {
    counts: [u16; 16],
    symbols: Vec<u16>,
}

impl Huffman {
    /// Builds the decoding table from per-symbol code lengths.
    fn from_lengths(lengths: &[u8]) -> Result<Self, InflateError> {
        let mut counts = [0u16; 16];
        for &length in lengths {
            if usize::from(length) >= counts.len() {
                return Err(InflateError::new(format!(
                    "a deflate code length of {length} is longer than 15 bits"
                )));
            }
            counts[usize::from(length)] += 1;
        }
        // Length 0 means "unused"; the canonical offsets ignore it.
        counts[0] = 0;

        let mut remaining = 1i32;
        for count in &counts[1..] {
            remaining = remaining * 2 - i32::from(*count);
            if remaining < 0 {
                return Err(InflateError::new(
                    "a deflate Huffman code is over-subscribed",
                ));
            }
        }

        let mut offsets = [0u16; 16];
        for length in 1..15 {
            offsets[length + 1] = offsets[length] + counts[length];
        }
        let mut symbols = vec![0u16; lengths.len()];
        for (symbol, &length) in lengths.iter().enumerate() {
            if length != 0 {
                let Some(slot) = symbols.get_mut(usize::from(offsets[usize::from(length)])) else {
                    return Err(InflateError::new(
                        "a deflate Huffman table has more symbols than codes",
                    ));
                };
                *slot = symbol as u16;
                offsets[usize::from(length)] += 1;
            }
        }
        Ok(Self { counts, symbols })
    }

    /// Decodes one symbol, one bit at a time.
    fn decode(&self, reader: &mut BitReader<'_>) -> Result<u16, InflateError> {
        let mut code = 0i32;
        let mut first = 0i32;
        let mut index = 0i32;
        for length in 1..16 {
            code |= reader.bits(1)? as i32;
            let count = i32::from(self.counts[length]);
            if code - first < count {
                let position = index + (code - first);
                return usize::try_from(position)
                    .ok()
                    .and_then(|position| self.symbols.get(position).copied())
                    .ok_or_else(|| {
                        InflateError::new("a deflate Huffman code points outside its table")
                    });
            }
            index += count;
            first = (first + count) << 1;
            code <<= 1;
        }
        Err(InflateError::new(
            "a deflate Huffman code is not part of its code set",
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The stored-block encoder: a 5-byte block with a one-byte header.
    fn stored_block_stream(payload: &[u8]) -> Vec<u8> {
        let mut stream = vec![0x01];
        let length = payload.len() as u16;
        stream.extend_from_slice(&length.to_le_bytes());
        stream.extend_from_slice(&(!length).to_le_bytes());
        stream.extend_from_slice(payload);
        stream
    }

    #[test]
    fn stored_block_round_trips() {
        let payload = b"the quick brown fox jumps over the lazy dog";
        let stream = stored_block_stream(payload);
        assert_eq!(
            inflate(&stream, payload.len()).expect("stored block decodes"),
            payload
        );
    }

    #[test]
    fn truncated_stream_is_an_error() {
        let payload = b"truncated";
        let mut stream = stored_block_stream(payload);
        stream.truncate(stream.len() - 1);
        assert!(inflate(&stream, payload.len()).is_err());
    }

    #[test]
    fn output_longer_than_the_declared_size_is_an_error() {
        let payload = b"declared size is a hard cap";
        let stream = stored_block_stream(payload);
        assert!(inflate(&stream, payload.len() - 1).is_err());
    }

    #[test]
    fn stored_block_with_a_bad_complement_is_rejected() {
        let mut stream = stored_block_stream(b"x");
        stream[2] ^= 0xff;
        assert!(inflate(&stream, 1).is_err());
    }

    #[test]
    fn fixed_huffman_literals_decode() {
        // Fixed-Huffman block (BFINAL=1, BTYPE=01) encoding the literal 'A'
        // followed by the end-of-block symbol 256: the 8-bit code for 'A' is
        // 0x71 written LSB first, the 7-bit code for 256 is zero.
        let stream = [0x73, 0x04, 0x00];
        assert_eq!(inflate(&stream, 1).expect("fixed block decodes"), b"A");
    }

    #[test]
    fn empty_length_input_is_an_error() {
        assert!(inflate(&[], 0).is_err());
    }
}
