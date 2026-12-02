// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

//! `tiangong hash <file> [--part <name>]...`
//!
//! Prints an FNV-1a 64 digest of the whole file, or of the named ZIP parts. The
//! digest is a change detector for regression tests, not a cryptographic
//! fingerprint; see [`crate::digest`] for why. Parts are read through the same
//! `zip` crate the format importers use, so this command adds no second ZIP
//! implementation to the workspace.

use std::fs;
use std::io::{Cursor, Read};

use zip::ZipArchive;

use crate::Failure;
use crate::args::{FlagSpec, ParsedArgs};
use crate::console::Console;
use crate::digest::{self, DIGEST_NAME};

const SYNTAX: &str = "hash <file> [--part <name>]...";
const FLAGS: &[FlagSpec] = &[FlagSpec::value("part")];
/// Caps a hostile archive so a wrong part name cannot flood the output.
const AVAILABLE_PARTS_LIMIT: usize = 40;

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
        for part in &parts {
            match read_part(&bytes, part) {
                Ok((data, compression)) => console.line(format!(
                    "part  {}  {part}  ({} bytes, {compression})",
                    digest::label(digest::fnv1a64(&data)),
                    data.len()
                )),
                Err(PartError::Missing) => {
                    failed += 1;
                    console.line(format!(
                        "error: part `{part}` is not in the package; available parts: {}",
                        available_parts(&bytes)
                    ));
                }
                Err(PartError::Invalid(message)) => {
                    failed += 1;
                    console.line(format!("error: part `{part}`: {message}"));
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

enum PartError {
    Missing,
    Invalid(String),
}

fn read_part(bytes: &[u8], part: &str) -> Result<(Vec<u8>, String), PartError> {
    let mut archive = ZipArchive::new(Cursor::new(bytes))
        .map_err(|error| PartError::Invalid(error.to_string()))?;
    let mut file = match archive.by_name(part) {
        Ok(file) => file,
        Err(zip::result::ZipError::FileNotFound) => return Err(PartError::Missing),
        Err(error) => return Err(PartError::Invalid(error.to_string())),
    };
    let compression = format!("{:?}", file.compression()).to_ascii_lowercase();
    let mut data = Vec::new();
    file.read_to_end(&mut data)
        .map_err(|error| PartError::Invalid(error.to_string()))?;
    Ok((data, compression))
}

/// Lists the entry names, capped so a huge archive cannot flood the output.
fn available_parts(bytes: &[u8]) -> String {
    let Ok(archive) = ZipArchive::new(Cursor::new(bytes)) else {
        return "the file is not a readable ZIP package".to_owned();
    };
    let mut names = match archive
        .file_names()
        .take(AVAILABLE_PARTS_LIMIT)
        .map(|name| name.map(|name| name.into_owned()))
        .collect::<Result<Vec<_>, _>>()
    {
        Ok(names) => names,
        Err(error) => return format!("the ZIP entry names are invalid: {error}"),
    };
    if archive.len() > AVAILABLE_PARTS_LIMIT {
        names.push(format!(
            "... and {} more",
            archive.len() - AVAILABLE_PARTS_LIMIT
        ));
    }
    names.join(", ")
}
