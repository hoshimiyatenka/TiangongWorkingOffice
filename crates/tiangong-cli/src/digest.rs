// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

//! A stable content digest.
//!
//! [`fnv1a64`] is the 64-bit FNV-1a hash. It is chosen because it is short,
//! dependency-free and deterministic across runs and platforms. It is **not**
//! cryptographic: collisions are constructible and it must not be used as a
//! signature or for integrity against an adversary. `hash` labels every digest
//! as `fnv1a64` for exactly that reason; SHA-256 is a documented follow-up that
//! would need a new third-party dependency.

/// The name printed next to every digest.
pub(crate) const DIGEST_NAME: &str = "fnv1a64";

const OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
const PRIME: u64 = 0x0000_0100_0000_01b3;

/// Returns the 64-bit FNV-1a hash of `bytes`.
pub(crate) fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash = OFFSET_BASIS;
    for &byte in bytes {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(PRIME);
    }
    hash
}

/// Formats a digest as `fnv1a64:<16 lowercase hex digits>`.
pub(crate) fn label(value: u64) -> String {
    format!("{DIGEST_NAME}:{value:016x}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_the_published_fnv1a64_vectors() {
        assert_eq!(label(fnv1a64(b"")), "fnv1a64:cbf29ce484222325");
        assert_eq!(label(fnv1a64(b"a")), "fnv1a64:af63dc4c8601ec8c");
        assert_eq!(label(fnv1a64(b"foobar")), "fnv1a64:85944171f73967e8");
    }

    #[test]
    fn one_changed_byte_changes_the_digest() {
        assert_ne!(fnv1a64(b"abcdef"), fnv1a64(b"abcdeg"));
        assert_eq!(fnv1a64(b"abcdef"), fnv1a64(b"abcdef"));
    }
}
