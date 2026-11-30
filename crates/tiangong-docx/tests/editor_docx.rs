// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

use std::fs;

use tiangong_docx::{
    Document, EditOutcome, Editor, Paragraph, TextPosition, TextRange, TextRun, import_docx_file,
    write_new_docx_file,
};

#[test]
fn synthetic_docx_cross_paragraph_edit_undo_redo_and_export_preserves_source_bytes() {
    let directory = tempfile::tempdir().unwrap();
    let source_path = directory.path().join("synthetic-source.docx");
    let export_path = directory.path().join("synthetic-export.docx");

    let source_document = Document::from_paragraphs([
        Paragraph::new(),
        Paragraph::from_runs([
            TextRun::new("第"),
            TextRun::new("一"),
            TextRun::new("段"),
            TextRun::new("\u{301}"),
            TextRun::new("👩"),
            TextRun::new("\u{200d}"),
            TextRun::new("💻"),
            TextRun::new("尾"),
        ]),
    ]);
    write_new_docx_file(&source_document, &source_path).unwrap();
    let source_bytes = fs::read(&source_path).unwrap();

    let imported = import_docx_file(&source_path).unwrap();
    let imported_document = imported.document().clone();
    let mut editor = Editor::new(imported.into_document());
    let outcome: EditOutcome = editor
        .replace(
            TextRange::new(TextPosition::new(0, 0), TextPosition::new(1, 3)),
            "新增段 😀\r\n下一段",
        )
        .unwrap();

    assert_eq!(outcome.selection().start(), TextPosition::new(1, 3));
    let edited_document = editor.document().clone();
    assert_eq!(
        editor.undo().unwrap().selection().start(),
        TextPosition::new(0, 0)
    );
    assert_eq!(editor.document(), &imported_document);
    assert_eq!(
        editor.redo().unwrap().selection().start(),
        TextPosition::new(1, 3)
    );
    assert_eq!(editor.document(), &edited_document);

    write_new_docx_file(editor.document(), &export_path).unwrap();
    assert_eq!(fs::read(&source_path).unwrap(), source_bytes);
    assert_eq!(
        import_docx_file(&export_path).unwrap().document(),
        &edited_document
    );
}
