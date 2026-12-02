// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

//! Measures peak working set while importing one DOCX file.
//!
//! Usage: `import_memory <file.docx>`
//!
//! The process peak is read through PowerShell's `Get-Process` so the example
//! does not need platform-specific unsafe code.

use std::env;
use std::process::Command;

use tiangong_docx::import_docx_file;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = env::args()
        .nth(1)
        .ok_or("usage: import_memory <file.docx>")?;
    let file_bytes = std::fs::metadata(&path)?.len();
    let peak_before = peak_working_set()?;

    let imported = import_docx_file(&path)?;

    let peak_after = peak_working_set()?;
    println!("file_bytes={file_bytes}");
    println!("peak_before_bytes={peak_before}");
    println!("peak_after_bytes={peak_after}");
    println!(
        "peak_delta_bytes={}",
        peak_after.saturating_sub(peak_before)
    );
    println!("paragraphs={}", imported.document().paragraphs().len());
    println!("read_only_regions={}", imported.warnings().len());
    std::hint::black_box(&imported);
    Ok(())
}

fn peak_working_set() -> Result<u64, Box<dyn std::error::Error>> {
    let process = std::process::id();
    let output = Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-Command",
            &format!("(Get-Process -Id {process}).PeakWorkingSet64"),
        ])
        .output()?;
    let text = String::from_utf8_lossy(&output.stdout);
    Ok(text.trim().parse()?)
}
