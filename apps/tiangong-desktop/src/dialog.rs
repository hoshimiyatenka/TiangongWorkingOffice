//! Native file and confirmation dialogs.
//!
//! The model cannot show a dialog — it has no window — so it reports
//! [`tiangong_app::Effect::PickOpen`] and friends, and this module answers. All
//! three calls block while the dialog is open, which freezes the window for as
//! long as the user is choosing. That is honest for a first window and is
//! recorded as a known limitation; a non-blocking dialog needs a callback on the
//! platform's own thread and a repaint when it answers.

use std::path::PathBuf;

use tiangong_session::DocumentFormat;
use tiangong_shell::CloseDecision;

/// The extensions the open dialog offers.
const OFFICE_EXTENSIONS: &[&str] = &["docx", "xlsx", "pptx"];

/// Asks the user for a file to open.
#[must_use]
pub fn pick_open() -> Option<PathBuf> {
    rfd::FileDialog::new()
        .set_title("打开文件")
        .add_filter("Office 文档", OFFICE_EXTENSIONS)
        .add_filter("Word 文档", &["docx"])
        .add_filter("Excel 工作簿", &["xlsx"])
        .add_filter("PowerPoint 演示文稿", &["pptx"])
        .pick_file()
}

/// Asks the user where to write the active document.
///
/// The suggested name keeps the tab's file name and the extension of its format,
/// so a save-as cannot turn a document into a different family by accident — the
/// session would refuse that anyway, but a dialog that pre-fills the wrong
/// extension would make the refusal look like a bug.
#[must_use]
pub fn pick_save(suggested_name: &str, format: DocumentFormat) -> Option<PathBuf> {
    let (label, extension) = match format {
        DocumentFormat::Spreadsheet => ("Excel 工作簿", "xlsx"),
        DocumentFormat::Presentation => ("PowerPoint 演示文稿", "pptx"),
        _ => ("Word 文档", "docx"),
    };
    rfd::FileDialog::new()
        .set_title("另存为")
        .set_file_name(suggested_name)
        .add_filter(label, &[extension])
        .save_file()
}

/// Asks what to do with a tab that has unsaved edits.
///
/// The three answers map onto the shell's own decisions: `Yes` writes first,
/// `No` discards, anything else keeps the tab.
#[must_use]
pub fn confirm_close(title: &str) -> CloseDecision {
    let answer = rfd::MessageDialog::new()
        .set_title("未保存的修改")
        .set_description(format!(
            "{title} 有未保存的修改。\n\n保存后再关闭，还是放弃这些修改？"
        ))
        .set_buttons(rfd::MessageButtons::YesNoCancel)
        .set_level(rfd::MessageLevel::Warning)
        .show();
    match answer {
        rfd::MessageDialogResult::Yes => CloseDecision::Save,
        rfd::MessageDialogResult::No => CloseDecision::Discard,
        _ => CloseDecision::Cancel,
    }
}
