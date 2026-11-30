// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

//! Reproducible editor performance and peak-memory measurements.
//!
//! The target is a dependency-free harness (`harness = false`), so every number
//! is reproducible with `cargo bench` and a PowerShell peak-working-set query
//! and no statistics crate is added to the dependency graph.
//!
//! Measurement rules:
//!
//! * Every timed operation is a single public API call (`Editor::insert`,
//!   `Editor::replace`, `Editor::delete`, `Editor::undo`, `Editor::redo`) on a
//!   paragraph that no earlier measured operation has touched. Timings were
//!   taken with `std::time::Instant` around exactly that call.
//! * Slot-bound edits insert at a run boundary (grapheme offset 24 of a
//!   two-run paragraph), so the editor updates slot bounds without splitting a
//!   run. Mid-run and range replacements split runs first and therefore take
//!   the slower splice path.
//! * Undo/redo are timed over the whole transaction stack created by the
//!   measured passes. `undo` also runs a second, untimed pass so the fixture can
//!   be compared byte for byte with its pre-edit fingerprint.
//! * Peak working set is read from the bench process itself with
//!   `Get-Process -Id <pid> PeakWorkingSet64`; the process ID is the bench
//!   process, not the PowerShell child.
//! * No allocation counting: the crate forbids `unsafe`, and a safe allocator
//!   wrapper would require a global allocator implementation that the benchmark
//!   cannot install without touching `src/`. Peak working set is the memory
//!   metric, and `HistoryStats::logical_bytes` is reported as the editor's own
//!   bounded-history accounting.
//!
//! Output is flat `key=value` lines for machine collection. Every scenario runs
//! in its own process so peak working set is not polluted by earlier fixtures.

#![forbid(unsafe_code)]

use std::process::Command;
use std::time::Instant;

use tiangong_docx::{
    DEFAULT_HISTORY_BUDGET_BYTES, DEFAULT_MAX_HISTORY_TRANSACTIONS, Document, Editor, Paragraph,
    TextPosition, TextRange, TextRun,
};

/// Graphemes per fixture run. Plain fixtures use one byte per grapheme for
/// ASCII text and three bytes per grapheme for Han text.
const RUN_CHARS: usize = 24;
/// Runs per plain/unicode fixture paragraph.
const RUNS_PER_PARAGRAPH: usize = 2;
/// Graphemes per fixture paragraph.
const PARAGRAPH_CHARS: usize = RUN_CHARS * RUNS_PER_PARAGRAPH;
/// Insert offset inside the first run, used for mid-run edits.
const MID_RUN_OFFSET: usize = RUN_CHARS / 3;
/// Exclusive end of the three-grapheme range replaced by the range pass.
const REPLACE_END_OFFSET: usize = MID_RUN_OFFSET + 3;
/// Offset used for edits inside emoji and combining-character paragraphs.
const UNICODE_EDGE_OFFSET: usize = 4;
/// Average plain-fixture run size in bytes (ASCII 24, Han 72).
const PLAIN_RUN_BYTES: usize = 48;
/// Emulated "no practical limit" history budget for the large-budget scenario.
const LARGE_HISTORY_BUDGET_BYTES: usize = 256 * 1024 * 1024;
/// Emulated "no practical limit" transaction cap for the large-budget scenario.
const LARGE_MAX_TRANSACTIONS: usize = 1_000_000;
/// Default paste payload size for the history-budget workload.
const DEFAULT_PASTE_BYTES: usize = 16 * 1024;

/// Correctness-relevant markers, including one combining sequence and one emoji.
const MARKERS: [&str; 4] = ["X", "天", "😀", "e\u{301}"];
/// Plain fixture seeds. Every character is one extended grapheme cluster, so
/// grapheme offsets and character offsets coincide in plain fixtures.
const PLAIN_SEEDS: [&str; 2] = [
    "Tiangong Office plain text kernel. ",
    "天工办公纯文字编辑内核段落边界",
];
/// Unicode fixture seeds.
const UNICODE_SEEDS: [&str; 3] = [
    "😀🚀✅🎯📌🧪👨\u{200d}👩\u{200d}👧\u{200d}👦",
    "e\u{301}cole nai\u{308}ve A\u{308}ngstro\u{308}m",
    "中文😀e\u{301}cole天工Office",
];

fn main() {
    let options = match Options::parse(std::env::args().skip(1)) {
        Ok(options) => options,
        Err(message) => {
            eprintln!("error: {message}");
            eprintln!("{}", usage());
            std::process::exit(2);
        }
    };
    let started = Instant::now();

    println!("bench=tiangong-docx-editor-perf-v1");
    println!("workload={}", options.workload.label());
    println!("size_mb_requested={}", options.size_mb);
    println!("edits={}", options.edits);
    println!("reps={}", options.reps);
    println!(
        "samples_per_pass={}",
        options.edits.saturating_mul(options.reps)
    );
    println!("budget={}", options.budget.label());
    println!("budget_bytes={}", options.budget.bytes());
    println!("max_transactions={}", options.budget.max_transactions());
    println!("release_like={}", !cfg!(debug_assertions));

    warm_up(&options);

    match options.workload {
        Workload::Multi | Workload::Paste => run_paragraph_workload(&options),
        Workload::Window => run_window_workload(&options),
        Workload::Unicode => run_unicode_workload(&options),
    }

    println!("total_runtime_ms={}", started.elapsed().as_millis());
}

/// Warms the allocator and the edit/undo code paths on a small scratch document
/// so the first measured pass is not biased by first-touch page faults.
fn warm_up(options: &Options) {
    let paragraphs = (0..256).map(plain_paragraph).collect::<Vec<_>>();
    let mut editor = options.budget.editor(Document::from_paragraphs(paragraphs));
    let payload = repeat_to_min_chars("天工Office warm up payload ", 64);
    for sample in 0..256 {
        let paragraph = sample % 256;
        editor
            .insert(TextPosition::new(paragraph, MID_RUN_OFFSET), MARKERS[0])
            .expect("warm-up insert");
        editor
            .insert(TextPosition::new(paragraph, 0), &payload)
            .expect("warm-up paste");
        editor
            .replace(
                TextRange::new(
                    TextPosition::new(paragraph, MID_RUN_OFFSET),
                    TextPosition::new(paragraph, REPLACE_END_OFFSET),
                ),
                MARKERS[1],
            )
            .expect("warm-up replace");
        while editor.undo().is_some() {}
    }
}

// ---------------------------------------------------------------------------
// Fixtures
// ---------------------------------------------------------------------------

/// A generated document plus the paragraph ranges the measured passes address.
struct Fixture {
    document: Document,
    /// First plain-zone paragraph index; unicode paragraphs occupy `0..zone_start`.
    zone_start: usize,
    /// Number of plain-zone paragraphs.
    zone_len: usize,
    /// Grapheme count of the single window paragraph, zero for other fixtures.
    window_graphemes: usize,
}

fn target_bytes(size_mb: u64) -> usize {
    usize::try_from(size_mb)
        .unwrap_or(usize::MAX)
        .saturating_mul(1024 * 1024)
}

fn repeat_to_chars(seed: &str, chars: usize) -> String {
    let seed_chars = seed.chars().count().max(1);
    let repeats = chars.div_ceil(seed_chars);
    seed.repeat(repeats).chars().take(chars).collect()
}

fn repeat_to_min_chars(seed: &str, chars: usize) -> String {
    let seed_chars = seed.chars().count().max(1);
    let repeats = chars.div_ceil(seed_chars).max(1);
    seed.repeat(repeats)
}

fn plain_paragraph(index: usize) -> Paragraph {
    let seed = PLAIN_SEEDS[index % PLAIN_SEEDS.len()];
    let runs = (0..RUNS_PER_PARAGRAPH)
        .map(|_| TextRun::new(repeat_to_chars(seed, RUN_CHARS)))
        .collect::<Vec<_>>();
    Paragraph::from_runs(runs)
}

fn unicode_paragraph(index: usize) -> Paragraph {
    let seed = UNICODE_SEEDS[index % UNICODE_SEEDS.len()];
    let runs = (0..RUNS_PER_PARAGRAPH)
        .map(|_| TextRun::new(repeat_to_min_chars(seed, 72)))
        .collect::<Vec<_>>();
    Paragraph::from_runs(runs)
}

fn text_bytes(paragraphs: &[Paragraph]) -> usize {
    paragraphs
        .iter()
        .flat_map(Paragraph::runs)
        .map(|run| run.text().len())
        .sum()
}

/// Builds the multi-paragraph fixture used by the `multi`, `paste`, and
/// `unicode` workloads.
///
/// Layout: a leading unicode zone (emoji, combining, mixed) followed by a plain
/// zone whose paragraphs carry two 24-grapheme runs. The plain zone is sized to
/// the requested body size and is also guaranteed to contain enough distinct
/// paragraphs for every measured pass, so no measured edit runs on a paragraph
/// that an earlier measured edit already restructured.
fn build_paragraph_fixture(options: &Options) -> Fixture {
    let target = target_bytes(options.size_mb);
    let operations = options.edits.saturating_mul(options.reps);
    let min_unicode = if options.workload == Workload::Unicode {
        operations.saturating_mul(3).saturating_add(16)
    } else {
        96
    };
    let unicode_count = (target / (PLAIN_RUN_BYTES * 50)).max(min_unicode);

    let mut paragraphs = Vec::with_capacity(unicode_count);
    for index in 0..unicode_count {
        paragraphs.push(unicode_paragraph(index));
    }
    let unicode_bytes = text_bytes(&paragraphs);
    let plain_paragraph_bytes = PLAIN_RUN_BYTES * RUNS_PER_PARAGRAPH;
    let plain_count = (target.saturating_sub(unicode_bytes) / plain_paragraph_bytes)
        .max(operations.saturating_mul(6).saturating_add(1024));
    paragraphs.reserve(plain_count);
    for index in 0..plain_count {
        paragraphs.push(plain_paragraph(index));
    }

    Fixture {
        document: Document::from_paragraphs(paragraphs),
        zone_start: unicode_count,
        zone_len: plain_count,
        window_graphemes: 0,
    }
}

/// Builds a single long paragraph, the worst case for grapheme-offset lookup.
fn build_window_fixture(options: &Options) -> Fixture {
    let run_count = (target_bytes(options.size_mb) / PLAIN_RUN_BYTES).max(8);
    let runs = (0..run_count)
        .map(|index| {
            TextRun::new(repeat_to_chars(
                PLAIN_SEEDS[index % PLAIN_SEEDS.len()],
                RUN_CHARS,
            ))
        })
        .collect::<Vec<_>>();
    Fixture {
        document: Document::from_paragraphs(vec![Paragraph::from_runs(runs)]),
        zone_start: 0,
        zone_len: 1,
        window_graphemes: run_count * RUN_CHARS,
    }
}

// ---------------------------------------------------------------------------
// Workloads
// ---------------------------------------------------------------------------

fn run_paragraph_workload(options: &Options) {
    let fixture = build_paragraph_fixture(options);
    let base = fingerprint(&fixture.document);
    println!(
        "document_paragraphs={}",
        fixture.document.paragraphs().len()
    );
    println!("document_runs={}", base.runs);
    println!("document_text_utf8_bytes={}", base.bytes);
    println!("fixture_fingerprint={:016x}", base.hash);
    println!("zone_unicode_paragraphs={}", fixture.zone_start);
    println!("zone_plain_paragraphs={}", fixture.zone_len);
    println!("paste_bytes={}", options.paste_bytes);
    report_peak_working_set("peak_ws_after_fixture_bytes", options);

    let layout = Layout {
        zone_start: fixture.zone_start,
        zone_len: fixture.zone_len,
    };
    let mut editor = options.budget.editor(fixture.document);
    let mut timings = Timings::default();
    let created = match options.workload {
        Workload::Multi => measure_multi_passes(&mut editor, &layout, options, &mut timings),
        Workload::Paste => measure_paste_pass(&mut editor, &layout, options, &mut timings),
        Workload::Window | Workload::Unicode => unreachable!("routed by the caller"),
    };
    finish_measured_scenario(&mut editor, base, options, &mut timings, created);
}

/// Slot-bound, mid-run, range replacement, and cross-paragraph join passes.
/// Returns the number of recorded edit transactions.
fn measure_multi_passes(
    editor: &mut Editor,
    layout: &Layout,
    options: &Options,
    timings: &mut Timings,
) -> usize {
    let samples = options.edits.saturating_mul(options.reps);
    for sample in 0..samples {
        let paragraph = layout.zone_start + sample;
        let marker = MARKERS[sample % MARKERS.len()];
        timed(&mut timings.insert_boundary, || {
            let outcome = editor
                .insert(TextPosition::new(paragraph, RUN_CHARS), marker)
                .expect("slot-bound insert position");
            assert!(outcome.changed(), "slot-bound insert reported no change");
        });
    }
    for sample in 0..samples {
        let paragraph = layout.zone_start + samples + sample;
        let marker = MARKERS[sample % MARKERS.len()];
        timed(&mut timings.insert_midrun, || {
            let outcome = editor
                .insert(TextPosition::new(paragraph, MID_RUN_OFFSET), marker)
                .expect("mid-run insert position");
            assert!(outcome.changed(), "mid-run insert reported no change");
        });
    }
    for sample in 0..samples {
        let paragraph = layout.zone_start + 2 * samples + sample;
        timed(&mut timings.replace_range, || {
            let range = TextRange::new(
                TextPosition::new(paragraph, MID_RUN_OFFSET),
                TextPosition::new(paragraph, REPLACE_END_OFFSET),
            );
            let outcome = editor.replace(range, "R").expect("range replace position");
            assert!(outcome.changed(), "range replace reported no change");
        });
    }
    // Cross-paragraph joins run last and consume paragraphs from the tail of the
    // plain zone, so the paragraph indices of the earlier passes never shift.
    for sample in 0..samples {
        let paragraph = layout.zone_start + layout.zone_len - 2 - 2 * sample;
        timed(&mut timings.delete_join, || {
            let range = TextRange::new(
                TextPosition::new(paragraph, PARAGRAPH_CHARS - 8),
                TextPosition::new(paragraph + 1, 8),
            );
            let outcome = editor.delete(range).expect("cross-paragraph delete range");
            assert!(
                outcome.changed(),
                "cross-paragraph delete reported no change"
            );
        });
    }
    samples * 4
}

/// Equal-size paste inserts, used to compare history budgets. Returns the
/// number of recorded edit transactions.
fn measure_paste_pass(
    editor: &mut Editor,
    layout: &Layout,
    options: &Options,
    timings: &mut Timings,
) -> usize {
    let payload = repeat_to_min_chars("天工Office paste payload 0123456789 ", options.paste_bytes);
    println!("paste_payload_utf8_bytes={}", payload.len());
    let samples = options.edits.saturating_mul(options.reps);
    for sample in 0..samples {
        let paragraph = layout.zone_start + sample;
        timed(&mut timings.paste, || {
            let outcome = editor
                .insert(TextPosition::new(paragraph, 0), &payload)
                .expect("paste insert position");
            assert!(outcome.changed(), "paste insert reported no change");
        });
    }
    samples
}

fn run_window_workload(options: &Options) {
    let fixture = build_window_fixture(options);
    let base = fingerprint(&fixture.document);
    let graphemes = fixture.window_graphemes;
    println!(
        "document_paragraphs={}",
        fixture.document.paragraphs().len()
    );
    println!("document_runs={}", base.runs);
    println!("document_text_utf8_bytes={}", base.bytes);
    println!("fixture_fingerprint={:016x}", base.hash);
    println!("window_graphemes={graphemes}");
    report_peak_working_set("peak_ws_after_fixture_bytes", options);

    // Distances from the paragraph start: the editor resolves a grapheme offset
    // by scanning the paragraph text, so this pass exposes the O(offset) term.
    let positions = [
        ("offset_start", 0),
        ("offset_one_eighth", graphemes / 8),
        ("offset_half", graphemes / 2),
        ("offset_seven_eighths", graphemes - graphemes / 8),
    ];
    let mut editor = options.budget.editor(fixture.document);
    for (label, position) in positions {
        println!("{label}_graphemes={position}");
        let mut insert_samples = Vec::new();
        let mut undo_samples = Vec::new();
        for _ in 0..options.reps {
            let started = Instant::now();
            let outcome = editor
                .insert(TextPosition::new(0, position), "X")
                .expect("window insert position");
            insert_samples.push(nanos_since(started));
            assert!(outcome.changed(), "window insert reported no change");

            let started = Instant::now();
            let undone = editor.undo().expect("undo after window insert");
            undo_samples.push(nanos_since(started));
            assert!(undone.changed(), "window undo reported no change");
        }
        report_samples(&format!("op_insert_{label}"), &mut insert_samples);
        report_samples(&format!("op_undo_{label}"), &mut undo_samples);
    }

    verify_restore(&editor, base);
    report_history(&editor);
    report_peak_working_set("peak_ws_final_bytes", options);
}

fn run_unicode_workload(options: &Options) {
    let fixture = build_paragraph_fixture(options);
    let base = fingerprint(&fixture.document);
    println!(
        "document_paragraphs={}",
        fixture.document.paragraphs().len()
    );
    println!("document_runs={}", base.runs);
    println!("document_text_utf8_bytes={}", base.bytes);
    println!("fixture_fingerprint={:016x}", base.hash);
    println!("zone_unicode_paragraphs={}", fixture.zone_start);
    println!("zone_plain_paragraphs={}", fixture.zone_len);
    report_peak_working_set("peak_ws_after_fixture_bytes", options);

    let layout = Layout {
        zone_start: fixture.zone_start,
        zone_len: fixture.zone_len,
    };
    let mut editor = options.budget.editor(fixture.document);
    let mut timings = Timings::default();
    let samples = options.edits.saturating_mul(options.reps);

    // Classes 0..3 map to emoji, combining, mixed, and plain paragraphs.
    let classes = ["emoji", "combining", "mixed", "plain"];
    for (class, name) in classes.iter().enumerate() {
        let mut inserts = Vec::new();
        let mut replaces = Vec::new();
        for sample in 0..samples {
            let paragraph = if class == 3 {
                layout.zone_start + sample
            } else {
                class + 3 * sample
            };
            let marker = MARKERS[sample % MARKERS.len()];
            // The range replacement uses a different marker than the insert so
            // the selected text never already equals the replacement text (that
            // case is a documented no-op and would distort the sample).
            let replacement = MARKERS[(sample + 1) % MARKERS.len()];
            timed(&mut inserts, || {
                let outcome = editor
                    .insert(TextPosition::new(paragraph, UNICODE_EDGE_OFFSET), marker)
                    .expect("unicode-class insert position");
                assert!(outcome.changed(), "unicode-class insert reported no change");
            });
            timed(&mut replaces, || {
                let range = TextRange::new(
                    TextPosition::new(paragraph, UNICODE_EDGE_OFFSET),
                    TextPosition::new(paragraph, UNICODE_EDGE_OFFSET + 1),
                );
                let outcome = editor
                    .replace(range, replacement)
                    .expect("unicode-class replace range");
                assert!(
                    outcome.changed(),
                    "unicode-class replace reported no change"
                );
            });
        }
        report_samples(&format!("op_insert_{name}"), &mut inserts);
        report_samples(&format!("op_replace_{name}"), &mut replaces);
    }

    finish_measured_scenario(&mut editor, base, options, &mut timings, samples * 8);
}

/// Undo/redo timing, restore verification, and final memory report.
fn finish_measured_scenario(
    editor: &mut Editor,
    base: Fingerprint,
    options: &Options,
    timings: &mut Timings,
    created: usize,
) {
    report_samples("op_insert_boundary", &mut timings.insert_boundary);
    report_samples("op_insert_midrun", &mut timings.insert_midrun);
    report_samples("op_replace_range", &mut timings.replace_range);
    report_samples("op_delete_join", &mut timings.delete_join);
    report_samples("op_paste", &mut timings.paste);

    let edited = fingerprint(editor.document());
    println!("edited_fingerprint={:016x}", edited.hash);
    println!("edited_text_utf8_bytes={}", edited.bytes);

    let undo_count = drain_undo(editor, &mut timings.undo);
    let after_undo = fingerprint(editor.document());
    let redo_count = drain_redo(editor, &mut timings.redo);
    let after_redo = fingerprint(editor.document());

    report_samples("op_undo", &mut timings.undo);
    report_samples("op_redo", &mut timings.redo);
    println!("transactions_created={created}");
    println!("undo_observed={undo_count}");
    println!("redo_observed={redo_count}");
    println!("history_evicted={}", undo_count < created);
    println!("undo_restores_base={}", after_undo == base);
    println!("redo_restores_edited={}", after_redo == edited);

    report_history(editor);

    // Second untimed undo pass: the fixture must return to its exact bytes.
    while editor.undo().is_some() {}
    println!(
        "second_undo_restores_base={}",
        fingerprint(editor.document()) == base
    );

    println!(
        "document_bytes_final={}",
        fingerprint(editor.document()).bytes
    );
    println!("peak_ws_final_bytes={}", peak_value(options));
}

fn report_history(editor: &Editor) {
    let stats = editor.history_stats();
    println!("history_undo_transactions={}", stats.undo_transactions);
    println!("history_redo_transactions={}", stats.redo_transactions);
    println!("history_logical_bytes={}", stats.logical_bytes);
    println!("history_budget_bytes={}", stats.budget_bytes);
    println!("history_max_transactions={}", stats.max_transactions);
}

fn verify_restore(editor: &Editor, base: Fingerprint) {
    let current = fingerprint(editor.document());
    println!("undo_restores_base={}", current == base);
}

// ---------------------------------------------------------------------------
// Measurement helpers
// ---------------------------------------------------------------------------

struct Layout {
    zone_start: usize,
    zone_len: usize,
}

#[derive(Default)]
struct Timings {
    insert_boundary: Vec<u64>,
    insert_midrun: Vec<u64>,
    replace_range: Vec<u64>,
    delete_join: Vec<u64>,
    paste: Vec<u64>,
    undo: Vec<u64>,
    redo: Vec<u64>,
}

fn nanos_since(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_nanos()).unwrap_or(u64::MAX)
}

fn timed(samples: &mut Vec<u64>, operation: impl FnOnce()) {
    let started = Instant::now();
    operation();
    samples.push(nanos_since(started));
}

fn drain_undo(editor: &mut Editor, samples: &mut Vec<u64>) -> usize {
    let mut count = 0;
    loop {
        let started = Instant::now();
        let Some(outcome) = editor.undo() else {
            break;
        };
        samples.push(nanos_since(started));
        assert!(outcome.changed(), "undo reported no change");
        count += 1;
    }
    count
}

fn drain_redo(editor: &mut Editor, samples: &mut Vec<u64>) -> usize {
    let mut count = 0;
    loop {
        let started = Instant::now();
        let Some(outcome) = editor.redo() else {
            break;
        };
        samples.push(nanos_since(started));
        assert!(outcome.changed(), "redo reported no change");
        count += 1;
    }
    count
}

fn report_samples(label: &str, samples: &mut [u64]) {
    if samples.is_empty() {
        println!("{label}_samples=0");
        return;
    }
    samples.sort_unstable();
    let p50 = percentile(samples, 50);
    let p95 = percentile(samples, 95);
    let total = samples
        .iter()
        .map(|sample| u128::from(*sample))
        .sum::<u128>();
    let mean = total / samples.len() as u128;
    println!("{label}_samples={}", samples.len());
    println!("{label}_p50_ns={p50}");
    println!("{label}_p95_ns={p95}");
    println!("{label}_mean_ns={mean}");
}

/// Nearest-rank percentile on already sorted samples.
fn percentile(sorted: &[u64], percent: usize) -> u64 {
    let index = (sorted.len() * percent).div_ceil(100).saturating_sub(1);
    sorted[index.min(sorted.len() - 1)]
}

// ---------------------------------------------------------------------------
// Fingerprint and memory
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
struct Fingerprint {
    paragraphs: usize,
    runs: usize,
    bytes: usize,
    hash: u64,
}

/// FNV-1a over paragraph boundaries and run bytes. Used only to prove that
/// undo/redo restore the exact document, without cloning a large fixture.
fn fingerprint(document: &Document) -> Fingerprint {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    let mut runs = 0usize;
    let mut bytes = 0usize;
    for paragraph in document.paragraphs() {
        for run in paragraph.runs() {
            runs += 1;
            bytes += run.text().len();
            for byte in run.text().as_bytes() {
                hash ^= u64::from(*byte);
                hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
            }
        }
        hash ^= 0x1f;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    Fingerprint {
        paragraphs: document.paragraphs().len(),
        runs,
        bytes,
        hash,
    }
}

fn report_peak_working_set(label: &str, options: &Options) {
    println!("{label}={}", peak_value(options));
}

fn peak_value(options: &Options) -> String {
    if !options.peak_ws {
        return "disabled".to_string();
    }
    match peak_working_set_bytes() {
        Some(bytes) => bytes.to_string(),
        None => "unavailable".to_string(),
    }
}

#[cfg(windows)]
fn peak_working_set_bytes() -> Option<u64> {
    let process_id = std::process::id();
    let script =
        format!("Get-Process -Id {process_id} | Select-Object -ExpandProperty PeakWorkingSet64");
    let output = Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    String::from_utf8_lossy(&output.stdout).trim().parse().ok()
}

#[cfg(not(windows))]
fn peak_working_set_bytes() -> Option<u64> {
    None
}

// ---------------------------------------------------------------------------
// Options
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
enum Workload {
    Multi,
    Window,
    Unicode,
    Paste,
}

impl Workload {
    fn parse(value: &str) -> Result<Self, String> {
        match value {
            "multi" => Ok(Self::Multi),
            "window" => Ok(Self::Window),
            "unicode" => Ok(Self::Unicode),
            "paste" => Ok(Self::Paste),
            other => Err(format!("unknown workload {other}")),
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Multi => "multi",
            Self::Window => "window",
            Self::Unicode => "unicode",
            Self::Paste => "paste",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Budget {
    Zero,
    Default,
    Large,
}

impl Budget {
    fn parse(value: &str) -> Result<Self, String> {
        match value {
            "zero" => Ok(Self::Zero),
            "default" => Ok(Self::Default),
            "large" => Ok(Self::Large),
            other => Err(format!("unknown budget {other}")),
        }
    }

    fn editor(self, document: Document) -> Editor {
        match self {
            Self::Zero => Editor::with_history_budget(document, 0),
            Self::Default => Editor::with_history_limits(
                document,
                DEFAULT_HISTORY_BUDGET_BYTES,
                DEFAULT_MAX_HISTORY_TRANSACTIONS,
            ),
            Self::Large => Editor::with_history_limits(
                document,
                LARGE_HISTORY_BUDGET_BYTES,
                LARGE_MAX_TRANSACTIONS,
            ),
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Zero => "zero",
            Self::Default => "default",
            Self::Large => "large",
        }
    }

    fn bytes(self) -> usize {
        match self {
            Self::Zero => 0,
            Self::Default => DEFAULT_HISTORY_BUDGET_BYTES,
            Self::Large => LARGE_HISTORY_BUDGET_BYTES,
        }
    }

    fn max_transactions(self) -> usize {
        match self {
            Self::Zero | Self::Default => DEFAULT_MAX_HISTORY_TRANSACTIONS,
            Self::Large => LARGE_MAX_TRANSACTIONS,
        }
    }
}

struct Options {
    workload: Workload,
    size_mb: u64,
    edits: usize,
    reps: usize,
    budget: Budget,
    paste_bytes: usize,
    peak_ws: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            workload: Workload::Multi,
            size_mb: 10,
            edits: 200,
            reps: 1,
            budget: Budget::Default,
            paste_bytes: DEFAULT_PASTE_BYTES,
            peak_ws: true,
        }
    }
}

impl Options {
    fn parse(mut args: impl Iterator<Item = String>) -> Result<Self, String> {
        let mut options = Self::default();
        while let Some(argument) = args.next() {
            let mut parts = argument.splitn(2, '=');
            let name = parts.next().unwrap_or_default().to_string();
            let inline = parts.next().map(str::to_string);
            match name.as_str() {
                "--workload" => {
                    let value = argument_value(&name, inline, &mut args)?;
                    options.workload = Workload::parse(&value)?;
                }
                "--size-mb" => {
                    let value = argument_value(&name, inline, &mut args)?;
                    options.size_mb = parse_number(&name, &value)?;
                }
                "--edits" => {
                    let value = argument_value(&name, inline, &mut args)?;
                    options.edits = parse_usize(&name, &value)?;
                }
                "--reps" => {
                    let value = argument_value(&name, inline, &mut args)?;
                    options.reps = parse_usize(&name, &value)?;
                }
                "--budget" => {
                    let value = argument_value(&name, inline, &mut args)?;
                    options.budget = Budget::parse(&value)?;
                }
                "--paste-bytes" => {
                    let value = argument_value(&name, inline, &mut args)?;
                    options.paste_bytes = parse_usize(&name, &value)?;
                }
                "--no-peak-ws" => options.peak_ws = false,
                // `cargo bench` appends this marker to every bench invocation.
                "--bench" | "--test" | "--nocapture" | "--exact" => {}
                "--help" | "-h" => return Err("requested help".to_string()),
                other => return Err(format!("unknown argument {other}")),
            }
        }
        if options.edits == 0 {
            return Err("--edits must be at least 1".to_string());
        }
        if options.reps == 0 {
            return Err("--reps must be at least 1".to_string());
        }
        if options.size_mb == 0 {
            return Err("--size-mb must be at least 1".to_string());
        }
        if options.paste_bytes == 0 {
            return Err("--paste-bytes must be at least 1".to_string());
        }
        Ok(options)
    }
}

fn argument_value(
    name: &str,
    inline: Option<String>,
    args: &mut impl Iterator<Item = String>,
) -> Result<String, String> {
    if let Some(value) = inline {
        return Ok(value);
    }
    args.next()
        .ok_or_else(|| format!("{name} requires a value, for example {name}=10"))
}

fn parse_number(name: &str, value: &str) -> Result<u64, String> {
    value
        .parse::<u64>()
        .map_err(|error| format!("invalid {name} value {value}: {error}"))
}

fn parse_usize(name: &str, value: &str) -> Result<usize, String> {
    value
        .parse::<usize>()
        .map_err(|error| format!("invalid {name} value {value}: {error}"))
}

fn usage() -> &'static str {
    "usage: cargo bench --bench editor_perf -- [options]

  --workload=multi|window|unicode|paste   measured workload (default multi)
  --size-mb=<n>                           body text size in MiB (default 10)
  --edits=<n>                             operations per pass (default 200)
  --reps=<n>                              repeats per operation (default 1)
  --budget=zero|default|large             history budget (default default)
  --paste-bytes=<n>                       paste payload size (default 16384)
  --no-peak-ws                            skip the PowerShell peak working set query"
}
