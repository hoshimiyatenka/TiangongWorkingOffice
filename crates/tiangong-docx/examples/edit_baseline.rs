// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

use std::time::Instant;

use tiangong_docx::{Document, Editor, Paragraph, TextPosition, TextRun};

const PARAGRAPH_COUNT: usize = 96;
const LONG_PARAGRAPH_BYTES: usize = 256 * 1024;
const RUN_BYTES: usize = 4 * 1024;
const OPERATION_COUNT: usize = 240;

fn generated_document() -> Document {
    let long_text = "0123456789abcdef".repeat(LONG_PARAGRAPH_BYTES / 16);
    let first = Paragraph::from_runs(
        long_text
            .as_bytes()
            .chunks(RUN_BYTES)
            .map(|chunk| TextRun::new(std::str::from_utf8(chunk).expect("ASCII chunk")))
            .collect::<Vec<_>>(),
    );
    let mut paragraphs = vec![first];
    for paragraph in 1..PARAGRAPH_COUNT {
        let mut runs = Vec::with_capacity(4);
        for run in 0..4 {
            runs.push(TextRun::new(format!(
                "段落{paragraph:03}-run{run:02}-天工Office-abcdef0123456789"
            )));
        }
        paragraphs.push(Paragraph::from_runs(runs));
    }
    Document::from_paragraphs(paragraphs)
}

fn total_text_utf8_bytes(document: &Document) -> usize {
    document
        .paragraphs()
        .iter()
        .map(|paragraph| {
            paragraph
                .runs()
                .iter()
                .map(|run| run.text().len())
                .sum::<usize>()
        })
        .sum()
}

fn median(samples: &mut [u128]) -> u128 {
    samples.sort_unstable();
    samples[samples.len() / 2]
}

fn percentile_95(samples: &mut [u128]) -> u128 {
    samples.sort_unstable();
    samples[(samples.len() * 95).div_ceil(100) - 1]
}

fn timed_edit(editor: &mut Editor, position: TextPosition, text: &str) -> u128 {
    let started = Instant::now();
    let outcome = editor.insert(position, text).expect("valid benchmark edit");
    let elapsed = started.elapsed();
    assert!(outcome.changed());
    elapsed.as_nanos()
}

fn timed_undo(editor: &mut Editor) -> u128 {
    let started = Instant::now();
    let outcome = editor.undo().expect("undo after benchmark edit");
    let elapsed = started.elapsed();
    assert!(outcome.changed());
    elapsed.as_nanos()
}

fn timed_redo(editor: &mut Editor) -> u128 {
    let started = Instant::now();
    let outcome = editor.redo().expect("redo after benchmark undo");
    let elapsed = started.elapsed();
    assert!(outcome.changed());
    elapsed.as_nanos()
}

fn main() {
    let document = generated_document();
    let generated_bytes = total_text_utf8_bytes(&document);
    let mut editor = Editor::new(document);
    let markers = ["X", "天", "😀", "e\u{301}"];
    let mut edit_samples = Vec::with_capacity(OPERATION_COUNT);
    let mut undo_samples = Vec::with_capacity(OPERATION_COUNT);
    let mut redo_samples = Vec::with_capacity(OPERATION_COUNT);

    for operation in 0..OPERATION_COUNT {
        let marker = markers[operation % markers.len()];
        let position = TextPosition::new(0, 64 + operation * 257);
        edit_samples.push(timed_edit(&mut editor, position, marker));
        undo_samples.push(timed_undo(&mut editor));
        redo_samples.push(timed_redo(&mut editor));
    }

    let stats = editor.history_stats();
    let total_expected_marker_bytes = markers
        .iter()
        .cycle()
        .take(OPERATION_COUNT)
        .map(|marker| marker.len())
        .sum::<usize>();

    println!("baseline=tiangong-docx-editor-fixed-v1");
    println!("generator=240_round_robin_small_inserts_release");
    println!("paragraphs={PARAGRAPH_COUNT}");
    println!("document_text_utf8_bytes={generated_bytes}");
    println!("long_paragraph_utf8_bytes={LONG_PARAGRAPH_BYTES}");
    println!("operations={OPERATION_COUNT}");
    println!("edit_ns_p50={}", median(&mut edit_samples));
    println!("edit_ns_p95={}", percentile_95(&mut edit_samples));
    println!("undo_ns_p50={}", median(&mut undo_samples));
    println!("undo_ns_p95={}", percentile_95(&mut undo_samples));
    println!("redo_ns_p50={}", median(&mut redo_samples));
    println!("redo_ns_p95={}", percentile_95(&mut redo_samples));
    println!("history_undo_transactions={}", stats.undo_transactions);
    println!("history_redo_transactions={}", stats.redo_transactions);
    println!("history_logical_bytes={}", stats.logical_bytes);
    println!("history_expected_marker_bytes={total_expected_marker_bytes}");
    println!("history_budget_bytes={}", stats.budget_bytes);
    println!("history_max_transactions={}", stats.max_transactions);
    println!("history_metric=utf8_payload_bytes_not_process_ram");
    println!("history_metadata_note=excludes_vec_allocation_string_capacity_and_command_metadata");

    assert_eq!(stats.logical_bytes, total_expected_marker_bytes);
    assert_eq!(stats.undo_transactions, OPERATION_COUNT);
    assert_eq!(stats.redo_transactions, 0);
    assert!(stats.logical_bytes < stats.budget_bytes);
}
