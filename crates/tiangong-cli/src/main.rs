// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

//! The `tiangong` binary: a thin wrapper around [`tiangong_cli::run`].
//!
//! All logic lives in the library so integration tests can call it directly.
//! This file only converts the process arguments, prints the captured output and
//! exits with the command's code. Stream writes are best-effort: a closed pipe
//! must not turn a finished command into a panic.

use std::io::Write;
use std::process::ExitCode;

fn main() -> ExitCode {
    let mut args = Vec::new();
    for argument in std::env::args_os().skip(1) {
        match argument.into_string() {
            Ok(text) => args.push(text),
            Err(argument) => {
                let mut stderr = std::io::stderr().lock();
                let _ = writeln!(
                    stderr,
                    "error: the argument `{}` is not valid UTF-8",
                    argument.to_string_lossy()
                );
                return ExitCode::from(2);
            }
        }
    }

    let outcome = tiangong_cli::run(&args);
    {
        let mut stdout = std::io::stdout().lock();
        let _ = stdout.write_all(outcome.stdout().as_bytes());
        let _ = stdout.flush();
    }
    {
        let mut stderr = std::io::stderr().lock();
        let _ = stderr.write_all(outcome.stderr().as_bytes());
        let _ = stderr.flush();
    }
    ExitCode::from(u8::try_from(outcome.exit_code()).unwrap_or(1))
}
