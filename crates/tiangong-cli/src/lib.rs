// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

//! Command-line and headless verification front end for Tiangong Office.
//!
//! [`run`] executes one invocation of the `tiangong` binary. It takes the
//! arguments *after* the program name and returns a [`CommandOutcome`] holding
//! the captured standard output, the captured standard error and the process
//! exit code, so an integration test can drive every subcommand without
//! spawning a process. `src/main.rs` is the thin wrapper that prints the two
//! strings and exits.
//!
//! The crate is a composition layer: it calls the public APIs of
//! [`tiangong_session`], [`tiangong_docx`], [`tiangong_xlsx`] and
//! [`tiangong_pptx`] and adds no parser, no writer and no third-party
//! dependency. Argument parsing and the FNV-1a content digest are hand-written
//! standard-library code; ZIP parts are read through the workspace's `zip`
//! dependency.
//!
//! # Subcommands
//!
//! | Command | Purpose |
//! | --- | --- |
//! | `inspect <file>...` | Detect the format and summarise each package |
//! | `verify <file>...` | Open through a session and report warnings |
//! | `hash <file> [--part <name>]...` | Print FNV-1a 64 digests of the file or of ZIP parts |
//! | `export <input> <output> [--new-docx]` | Write a fidelity copy or a body-only DOCX |
//! | `replace <docx> <output> --find <t> --with <t>` | Replace text in DOCX paragraphs |
//! | `benchmark [--paragraphs N] [--bytes B] [--reps R]` | In-memory editor smoke benchmark |
//! | `validate <file>` | Round-trip validation through the format crates |
//! | `import <input> <output>` | Dump imported text into a new minimal DOCX |
//!
//! # Exit codes
//!
//! - [`EXIT_OK`] (`0`): the command completed its work.
//! - [`EXIT_FAILURE`] (`1`): the command ran and its work failed — an
//!   unreadable or malformed file, an unsupported export, a failed round trip,
//!   or at least one failed file in a multi-file command.
//! - [`EXIT_USAGE`] (`2`): the arguments could not be interpreted — no
//!   subcommand, an unknown subcommand, an unknown flag or a missing value.
//!
//! `inspect` and `verify` accept several files, report every file and continue
//! after a failure; their exit code is [`EXIT_FAILURE`] when at least one file
//! failed.
//!
//! # Digests
//!
//! `hash` prints an FNV-1a 64-bit digest (`fnv1a64`), not SHA-256. A
//! cryptographic hash would need a new third-party dependency, which this
//! workflow deliberately does not add; the follow-up is recorded in
//! `docs/workflows/N-cli.md`.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

use args::UsageError;
use console::Console;

mod args;
mod commands;
mod console;
mod digest;

/// The exit code of a command that completed its work.
pub const EXIT_OK: i32 = 0;

/// The exit code of a command that ran and failed.
pub const EXIT_FAILURE: i32 = 1;

/// The exit code of an invocation whose arguments could not be interpreted.
pub const EXIT_USAGE: i32 = 2;

/// The captured result of one command-line invocation.
///
/// Standard output and standard error are kept separate and complete, so a
/// caller can assert on either without parsing a merged stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandOutcome {
    stdout: String,
    stderr: String,
    exit_code: i32,
}

impl CommandOutcome {
    fn new(stdout: String, stderr: String, exit_code: i32) -> Self {
        Self {
            stdout,
            stderr,
            exit_code,
        }
    }

    /// Returns everything the command wrote to standard output.
    #[must_use]
    pub fn stdout(&self) -> &str {
        &self.stdout
    }

    /// Returns everything the command wrote to standard error.
    #[must_use]
    pub fn stderr(&self) -> &str {
        &self.stderr
    }

    /// Returns the process exit code: [`EXIT_OK`], [`EXIT_FAILURE`] or
    /// [`EXIT_USAGE`].
    #[must_use]
    pub fn exit_code(&self) -> i32 {
        self.exit_code
    }

    /// Returns whether the command succeeded.
    #[must_use]
    pub fn is_success(&self) -> bool {
        self.exit_code == EXIT_OK
    }
}

/// Runs one invocation with the arguments that follow the program name.
///
/// This never panics on user input: a bad argument, a missing file and a
/// malformed package all become output plus a nonzero exit code.
#[must_use]
pub fn run(args: &[String]) -> CommandOutcome {
    let mut console = Console::new();
    let exit_code = match dispatch(args, &mut console) {
        Ok(code) => code,
        Err(failure) => {
            failure.report(&mut console);
            failure.exit_code()
        }
    };
    console.into_outcome(exit_code)
}

/// A command failure, split by the exit-code contract.
#[derive(Debug)]
pub(crate) enum Failure {
    /// The arguments were not acceptable.
    Usage(UsageError),
    /// The command ran and its work failed.
    Command(String),
}

impl Failure {
    /// Builds a work failure with a human-readable message.
    pub(crate) fn command(message: impl Into<String>) -> Self {
        Self::Command(message.into())
    }

    fn exit_code(&self) -> i32 {
        match self {
            Self::Usage(_) => EXIT_USAGE,
            Self::Command(_) => EXIT_FAILURE,
        }
    }

    fn report(&self, console: &mut Console) {
        match self {
            Self::Usage(error) => {
                console.error(format!("error: {}", error.message()));
                console.error(format!("usage: tiangong {}", error.usage()));
                console.error("run `tiangong --help` for the command list");
            }
            Self::Command(message) => console.error(format!("error: {message}")),
        }
    }
}

impl From<UsageError> for Failure {
    fn from(error: UsageError) -> Self {
        Self::Usage(error)
    }
}

const SUBCOMMANDS: [&str; 8] = [
    "inspect",
    "verify",
    "hash",
    "export",
    "replace",
    "benchmark",
    "validate",
    "import",
];

const GENERAL_USAGE: &str = "<command> [arguments]";

fn dispatch(tokens: &[String], console: &mut Console) -> Result<i32, Failure> {
    let Some((command, rest)) = tokens.split_first() else {
        return Err(Failure::Usage(UsageError::new(
            "no subcommand given",
            GENERAL_USAGE,
        )));
    };
    match command.as_str() {
        "--help" | "-h" | "help" => {
            print_help(console);
            return Ok(EXIT_OK);
        }
        "--version" | "-V" => {
            console.line(format!("tiangong {}", env!("CARGO_PKG_VERSION")));
            return Ok(EXIT_OK);
        }
        _ => {}
    }
    if command.starts_with('-') {
        return Err(Failure::Usage(UsageError::new(
            format!("unknown global option `{command}`"),
            GENERAL_USAGE,
        )));
    }
    if !SUBCOMMANDS.contains(&command.as_str()) {
        return Err(Failure::Usage(UsageError::new(
            format!("unknown subcommand `{command}`"),
            GENERAL_USAGE,
        )));
    }
    if rest.iter().any(|token| token == "--help" || token == "-h") {
        print_help(console);
        return Ok(EXIT_OK);
    }
    let code = match command.as_str() {
        "inspect" => commands::inspect::run(rest, console),
        "verify" => commands::verify::run(rest, console),
        "hash" => commands::hash::run(rest, console),
        "export" => commands::export::run(rest, console),
        "replace" => commands::replace::run(rest, console),
        "benchmark" => commands::benchmark::run(rest, console),
        "validate" => commands::validate::run(rest, console),
        "import" => commands::import::run(rest, console),
        // Filtered by `SUBCOMMANDS` above; kept total for the compiler.
        other => {
            return Err(Failure::Usage(UsageError::new(
                format!("unknown subcommand `{other}`"),
                GENERAL_USAGE,
            )));
        }
    }?;
    Ok(code)
}

fn print_help(console: &mut Console) {
    for line in [
        "tiangong - command-line and headless verification front end for Tiangong Office",
        "",
        "usage: tiangong <command> [arguments]",
        "",
        "commands:",
        "  inspect <file>...                      detect the format and summarise each package",
        "  verify <file>...                       open through a session and print warnings",
        "  hash <file> [--part <name>]...         print fnv1a64 digests of the file or ZIP parts",
        "  export <input> <output> [--new-docx]   write a fidelity copy or a body-only DOCX",
        "  replace <docx> <output> --find <text> --with <text>",
        "                                         replace text in DOCX paragraphs, then save a fidelity copy",
        "  benchmark [--paragraphs N] [--bytes B] [--reps R]",
        "                                         in-memory editor smoke benchmark (no files)",
        "  validate <file>                        round-trip validation through the format crates",
        "  import <input> <output>                dump imported text into a new minimal DOCX",
        "",
        "global options:",
        "  --help, -h                             print this help",
        "  --version, -V                          print the crate version",
        "",
        "exit codes:",
        "  0  success",
        "  1  the command ran and failed (bad file, unsupported export, failed validation)",
        "  2  usage error (unknown command, unknown option, missing or extra argument)",
        "",
        "notes:",
        "  Output is human-readable text on stdout; diagnostics go to stderr.",
        "  Digests are fnv1a64, a non-cryptographic content digest, not SHA-256.",
        "  Only DOCX has a body-only export; all three families save fidelity copies.",
        "",
        "documentation: docs/workflows/N-cli.md",
    ] {
        if line.is_empty() {
            console.blank();
        } else {
            console.line(line);
        }
    }
}
