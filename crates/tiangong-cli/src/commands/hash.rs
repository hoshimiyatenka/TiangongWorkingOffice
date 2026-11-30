// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

//! `tiangong hash <file> [--part <name>]...`
//!
//! Prints an FNV-1a 64 digest of the whole file, or of the named ZIP parts. The
//! digest is a change detector for regression tests, not a cryptographic
//! fingerprint; see [`crate::digest`] for why.

use std::fs;

use crate::Failure;
use crate::args::{FlagSpec, ParsedArgs};
use crate::console::Console;
use crate::digest::{self, DIGEST_NAME};
use crate::zipread;

const SYNTAX: &str = "hash <file> [--part <name>]...";
const FLAGS: &[FlagSpec] = &[FlagSpec::value("part")];

pub(crate) fn run(tokens: &[String], console: &mut Console) -> Result<i32, Failure> {
    let mut args = ParsedArgs::parse(tokens, "hash", FLAGS, SYNTAX)?;
    args.expect_positionals(1, 1, SYNTAX)?;
    let parts = args.take_values("part", SYNTAX)?;
    let path = args.positionals()[0].clone();

    let bytes = fs::read(&path)
        .map_err(|error| Failure::command(format!("cannot read `{path}`: {error}")))?;

    let mut failed = 0;
    if parts.is_empty() {
        console.line(format!(
            "file  {}  {path}  ({} bytes)",
            digest::label(digest::fnv1a64(&bytes)),
            bytes.len()
        ));
    } else {
        let entries = zipread::entries(&bytes).map_err(|error| {
            Failure::command(format!("cannot read `{path}` as a ZIP package: {error}"))
        })?;
        for part in &parts {
            match entries.iter().find(|entry| entry.name() == part) {
                Some(entry) => match zipread::read_entry(&bytes, entry) {
                    Ok(data) => console.line(format!(
                        "part  {}  {part}  ({} bytes, {})",
                        digest::label(digest::fnv1a64(&data)),
                        data.len(),
                        entry.compression()
                    )),
                    Err(error) => {
                        failed += 1;
                        console.line(format!("error: part `{part}`: {error}"));
                    }
                },
                None => {
                    failed += 1;
                    console.line(format!(
                        "error: part `{part}` is not in the package; available parts: {}",
                        available_parts(&entries)
                    ));
                }
            }
        }
    }
    console.line(format!(
        "note: {DIGEST_NAME} is a non-cryptographic content digest, not SHA-256; \
         a cryptographic digest needs a new dependency and is a documented follow-up"
    ));
    Ok(if failed > 0 {
        crate::EXIT_FAILURE
    } else {
        crate::EXIT_OK
    })
}

/// Lists the entry names, capped so a huge archive cannot flood the output.
fn available_parts(entries: &[zipread::ZipEntry]) -> String {
    const LIMIT: usize = 40;
    let mut names = entries
        .iter()
        .take(LIMIT)
        .map(|entry| entry.name().to_owned())
        .collect::<Vec<_>>();
    if entries.len() > LIMIT {
        names.push(format!("... and {} more", entries.len() - LIMIT));
    }
    names.join(", ")
}
