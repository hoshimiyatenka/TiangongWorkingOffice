//! UI-independent shell state for Tiangong Office.
//!
//! The desktop shell has three jobs this crate does not do: opening windows,
//! showing file dialogs and drawing. Everything else the shell must decide is
//! here, so the rules can be tested without a window, a compositor or a
//! pointer: which files are open, whether a tab may close, what a save attempt
//! did, and which editing capabilities a tab reports.
//!
//! # Why this is separate from `tiangong-session`
//!
//! A [`tiangong_session::Session`] is one document and the authority for its
//! dirty flag and its save outcome. The shell is the layer above it: it owns
//! the set of open sessions, allocates identities, keeps the recent-file list
//! and turns a close request into a decision. Keeping the two apart is what
//! lets a tab be closed without re-deriving the save rules, and it is why this
//! crate never writes a package itself — every write goes through
//! `Session::save` or `Session::save_as`.
//!
//! # The close policy
//!
//! A clean tab closes without asking. A modified tab does not: it reports
//! [`CloseOutcome::NeedsDecision`] and stays open until the caller answers with
//! [`Shell::resolve_close`]. That answer is the whole policy — discard, save
//! first, or cancel — and nothing else in this crate silently drops edits.
//! Closing a session that is already gone is an error, not a no-op, because a
//! caller that lost track of a tab has a bug the shell should not mask.
//!
//! # Capabilities
//!
//! [`Capabilities`] is derived from the format, not from the file: the
//! spreadsheets and presentations in this workspace have no undo stack, so a
//! spreadsheet tab must not advertise undo. A shell that showed an Undo button
//! for a workbook would be promising an operation that does not exist.

use std::fmt;
use std::path::{Path, PathBuf};

use tiangong_session::{
    DEFAULT_RECENT_FILES_CAPACITY, DocumentFormat, RecentFiles, SaveState, Session, SessionError,
    SessionWarning,
};

/// Identifies one open tab for as long as it is open.
///
/// Identities are allocated in order and never reused, so a stale identity from
/// a closed tab can be rejected rather than silently addressing a newer one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SessionId(u64);

impl SessionId {
    /// Creates an identity from a number.
    ///
    /// Allocation belongs to [`Shell::open`]; this exists so a caller can carry
    /// an identity across a boundary that cannot hold the `Shell` itself, such
    /// as a UI message queue. Forging one is harmless: a number that names no
    /// open tab is rejected with [`ShellError::UnknownSession`].
    #[must_use]
    pub const fn new(value: u64) -> Self {
        Self(value)
    }

    /// Returns the numeric identity, for logging and test diagnostics.
    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }
}

impl fmt::Display for SessionId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "tab {}", self.0)
    }
}

/// What a shell can do to an open document.
///
/// This is a property of the format as implemented here, not of the particular
/// file, so it is safe to compute once when a tab opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Capabilities {
    /// The tab accepts typed edits through its format editor.
    pub edit: bool,
    /// The tab can undo and redo those edits.
    pub undo_redo: bool,
    /// The tab can save in place with the fidelity writer.
    pub save: bool,
    /// The tab can save under a new name.
    pub save_as: bool,
    /// The tab can discard in-memory edits and reload from disk.
    pub revert: bool,
}

impl Capabilities {
    /// Returns the capabilities of one format as this workspace implements it.
    #[must_use]
    pub const fn of(format: DocumentFormat) -> Self {
        match format {
            // The word editor keeps an undo stack; the spreadsheet and
            // presentation editors apply commands immediately and keep none,
            // so advertising undo for them would be a lie.
            DocumentFormat::Word => Self {
                edit: true,
                undo_redo: true,
                save: true,
                save_as: true,
                revert: true,
            },
            DocumentFormat::Spreadsheet => Self {
                edit: true,
                undo_redo: false,
                save: true,
                save_as: true,
                revert: true,
            },
            DocumentFormat::Presentation => Self {
                edit: true,
                undo_redo: false,
                save: true,
                save_as: true,
                revert: true,
            },
            // `DocumentFormat` is non-exhaustive and detection currently only
            // produces the three families above, so this arm is unreachable
            // today. If a fourth family ever appears, the honest answer is
            // "this shell implements no editor for it": promising edits the
            // workspace cannot make is worse than showing a read-only tab.
            _ => Self {
                edit: false,
                undo_redo: false,
                save: false,
                save_as: false,
                revert: false,
            },
        }
    }
}

/// One open tab: its session, its identity and the state the shell shows.
#[derive(Debug)]
pub struct Tab {
    id: SessionId,
    session: Session,
    capabilities: Capabilities,
}

impl Tab {
    /// Returns the tab identity.
    #[must_use]
    pub const fn id(&self) -> SessionId {
        self.id
    }

    /// Borrows the underlying session.
    #[must_use]
    pub const fn session(&self) -> &Session {
        &self.session
    }

    /// Borrows the underlying session for editing.
    #[must_use]
    pub const fn session_mut(&mut self) -> &mut Session {
        &mut self.session
    }

    /// Returns the detected format.
    #[must_use]
    pub fn format(&self) -> DocumentFormat {
        self.session.format()
    }

    /// Returns the path the session saves to.
    #[must_use]
    pub fn path(&self) -> &Path {
        self.session.path()
    }

    /// Returns the file name to show in a tab strip, without its directory.
    ///
    /// A path whose last component cannot be named falls back to the whole
    /// path, because a tab with no label is worse than a long one.
    #[must_use]
    pub fn title(&self) -> String {
        self.session.path().file_name().map_or_else(
            || self.session.path().display().to_string(),
            |name| name.to_string_lossy().into_owned(),
        )
    }

    /// Returns whether the document has unsaved edits.
    #[must_use]
    pub fn is_modified(&self) -> bool {
        self.session.is_modified()
    }

    /// Returns what the last save attempt did.
    #[must_use]
    pub fn save_state(&self) -> &SaveState {
        self.session.save_state()
    }
    /// Returns the editing capabilities of this tab.
    #[must_use]
    pub const fn capabilities(&self) -> Capabilities {
        self.capabilities
    }

    /// Returns the import warnings the session reports.
    #[must_use]
    pub fn warnings(&self) -> Vec<SessionWarning> {
        self.session.warnings()
    }
}

/// Why opening a file failed, in terms the shell can act on.
///
/// The session error text is kept verbatim in [`OpenError::message`] so the UI
/// can show it, while [`OpenError::kind`] lets the shell pick a recovery
/// affordance without parsing that text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenError {
    path: PathBuf,
    kind: OpenFailure,
    message: String,
}

impl OpenError {
    /// Creates an open failure.
    #[must_use]
    pub fn new(path: impl Into<PathBuf>, kind: OpenFailure, message: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            kind,
            message: message.into(),
        }
    }

    /// Returns the path that failed to open.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Returns the machine-discriminable cause.
    #[must_use]
    pub const fn kind(&self) -> OpenFailure {
        self.kind
    }

    /// Returns the session's message, verbatim.
    #[must_use]
    pub fn message(&self) -> &str {
        &self.message
    }
}

impl fmt::Display for OpenError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}: {}", self.path.display(), self.message)
    }
}

impl std::error::Error for OpenError {}

/// The causes a shell distinguishes when a file will not open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenFailure {
    /// The path names a legacy binary Office format, which is refused.
    LegacyFormat,
    /// The file is not a read-only OOXML package this workspace can import.
    NotAPackage,
    /// The package is OOXML but corrupt or outside the three families.
    CorruptPackage,
    /// The file could not be read or written.
    Io,
    /// Something else the session reported.
    Other,
}

/// What a close request did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseOutcome {
    /// The tab was clean and is now closed.
    Closed,
    /// The tab has unsaved edits; the caller must choose.
    NeedsDecision,
    /// The caller answered with save, and the save failed, so the tab stays.
    SaveFailed,
    /// The caller answered with cancel, so the tab stays.
    Cancelled,
}

/// The caller's answer to [`CloseOutcome::NeedsDecision`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseDecision {
    /// Throw the edits away and close.
    Discard,
    /// Write the file, then close only if the write succeeded.
    Save,
    /// Keep the tab open.
    Cancel,
}

/// Something the shell reports to the UI.
///
/// One event carries one fact; the UI redraws from the tab list afterwards
/// rather than reconstructing state from a stream of deltas.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShellEvent {
    /// A tab opened and its import warnings are known.
    Opened {
        /// The new tab.
        id: SessionId,
        /// The detected format.
        format: DocumentFormat,
        /// The path the session saves to.
        path: PathBuf,
        /// Import warnings, in session order.
        warnings: Vec<String>,
    },
    /// A tab's document changed, so its dirty indicator may have.
    Modified {
        /// The changed tab.
        id: SessionId,
        /// Whether the document now has unsaved edits.
        modified: bool,
    },
    /// A save attempt succeeded.
    SaveCompleted {
        /// The tab that was saved.
        id: SessionId,
        /// The path now on disk.
        path: PathBuf,
        /// Whether the destination was the session's own path.
        in_place: bool,
    },
    /// A save attempt failed; the tab keeps its edits and stays dirty.
    SaveFailed {
        /// The tab that failed to save.
        id: SessionId,
        /// The destination that was attempted.
        path: PathBuf,
        /// The writer's message, verbatim.
        message: String,
    },
    /// A tab closed.
    Closed {
        /// The identity that is no longer valid.
        id: SessionId,
    },
    /// An open attempt failed, so no tab was created.
    OpenFailed {
        /// The path that failed.
        path: PathBuf,
        /// Why it failed.
        failure: OpenFailure,
    },
}

impl ShellEvent {
    /// Returns the tab this event is about, when it has one.
    #[must_use]
    pub const fn session(&self) -> Option<SessionId> {
        match self {
            Self::Opened { id, .. }
            | Self::Modified { id, .. }
            | Self::SaveCompleted { id, .. }
            | Self::SaveFailed { id, .. }
            | Self::Closed { id } => Some(*id),
            Self::OpenFailed { .. } => None,
        }
    }
}

/// The shell: open tabs, recent files and the events of the last command.
///
/// `events()` holds what the most recent command reported. It is replaced, not
/// appended, so a caller that draws after every command sees exactly the change
/// that command made.
#[derive(Debug)]
pub struct Shell {
    tabs: Vec<Tab>,
    next_id: u64,
    recent: RecentFiles,
    events: Vec<ShellEvent>,
}

impl Default for Shell {
    fn default() -> Self {
        Self::new()
    }
}

impl Shell {
    /// Creates an empty shell with the default recent-files capacity.
    #[must_use]
    pub fn new() -> Self {
        Self::with_recent_capacity(DEFAULT_RECENT_FILES_CAPACITY)
    }

    /// Creates an empty shell with a given recent-files capacity.
    #[must_use]
    pub fn with_recent_capacity(capacity: usize) -> Self {
        Self {
            tabs: Vec::new(),
            next_id: 1,
            recent: RecentFiles::new(capacity),
            events: Vec::new(),
        }
    }

    /// Returns the open tabs in open order.
    #[must_use]
    pub fn tabs(&self) -> &[Tab] {
        &self.tabs
    }

    /// Returns the events reported by the most recent command.
    #[must_use]
    pub fn events(&self) -> &[ShellEvent] {
        &self.events
    }

    /// Returns the recent-file list.
    #[must_use]
    pub const fn recent(&self) -> &RecentFiles {
        &self.recent
    }

    /// Returns the tab with `id`, when it is open.
    #[must_use]
    pub fn tab(&self, id: SessionId) -> Option<&Tab> {
        self.tabs.iter().find(|tab| tab.id == id)
    }

    /// Returns the tab with `id` for editing, when it is open.
    #[must_use]
    pub fn tab_mut(&mut self, id: SessionId) -> Option<&mut Tab> {
        self.tabs.iter_mut().find(|tab| tab.id == id)
    }

    /// Returns whether `id` names an open tab.
    #[must_use]
    pub fn contains(&self, id: SessionId) -> bool {
        self.tab(id).is_some()
    }

    /// Opens `path` as a new tab.
    ///
    /// A failure creates no tab and adds nothing to the recent list: a shell
    /// that recorded paths it could not open would offer the user files that do
    /// not work. On success the path becomes the most recent entry.
    pub fn open(&mut self, path: impl AsRef<Path>) -> Result<SessionId, OpenError> {
        self.events.clear();
        let path = path.as_ref();
        let session = Session::open(path).map_err(|error| {
            let failure = classify(&error);
            self.events.push(ShellEvent::OpenFailed {
                path: path.to_path_buf(),
                failure,
            });
            OpenError::new(path, failure, error.to_string())
        })?;
        let id = SessionId(self.next_id);
        self.next_id += 1;
        let format = session.format();
        let warnings: Vec<String> = session.warnings().iter().map(ToString::to_string).collect();
        self.events.push(ShellEvent::Opened {
            id,
            format,
            path: path.to_path_buf(),
            warnings,
        });
        self.tabs.push(Tab {
            id,
            capabilities: Capabilities::of(format),
            session,
        });
        self.recent.add(path);
        Ok(id)
    }

    /// Requests closing `id` and reports what happened.
    ///
    /// A clean tab closes immediately. A modified tab reports
    /// [`CloseOutcome::NeedsDecision`] and stays open until
    /// [`Shell::resolve_close`] is called. An unknown identity is an error.
    pub fn close(&mut self, id: SessionId) -> Result<CloseOutcome, ShellError> {
        self.events.clear();
        let tab = self.tab(id).ok_or(ShellError::UnknownSession { id })?;
        if tab.is_modified() {
            return Ok(CloseOutcome::NeedsDecision);
        }
        self.remove(id);
        Ok(CloseOutcome::Closed)
    }

    /// Answers a pending close decision for `id`.
    ///
    /// [`CloseDecision::Discard`] closes without writing anything, so the
    /// caller must only offer it after the user confirmed. [`CloseDecision::Save`]
    /// saves first and closes only on success: a failed save leaves the tab
    /// open with its edits and a recorded failure. [`CloseDecision::Cancel`]
    /// closes nothing.
    pub fn resolve_close(
        &mut self,
        id: SessionId,
        decision: CloseDecision,
    ) -> Result<CloseOutcome, ShellError> {
        self.events.clear();
        if !self.contains(id) {
            return Err(ShellError::UnknownSession { id });
        }
        match decision {
            CloseDecision::Cancel => Ok(CloseOutcome::Cancelled),
            CloseDecision::Discard => {
                self.remove(id);
                Ok(CloseOutcome::Closed)
            }
            CloseDecision::Save => {
                let Some(tab) = self.tab_mut(id) else {
                    return Err(ShellError::UnknownSession { id });
                };
                let path = tab.path().to_path_buf();
                match tab.session_mut().save() {
                    Ok(()) => {
                        self.events.push(ShellEvent::SaveCompleted {
                            id,
                            path,
                            in_place: true,
                        });
                        self.remove(id);
                        Ok(CloseOutcome::Closed)
                    }
                    Err(error) => {
                        self.events.push(ShellEvent::SaveFailed {
                            id,
                            path,
                            message: error.to_string(),
                        });
                        Ok(CloseOutcome::SaveFailed)
                    }
                }
            }
        }
    }

    /// Saves `id` to its own path.
    pub fn save(&mut self, id: SessionId) -> Result<(), ShellError> {
        self.events.clear();
        let Some(tab) = self.tab_mut(id) else {
            return Err(ShellError::UnknownSession { id });
        };
        let path = tab.path().to_path_buf();
        match tab.session_mut().save() {
            Ok(()) => {
                self.events.push(ShellEvent::SaveCompleted {
                    id,
                    path,
                    in_place: true,
                });
                Ok(())
            }
            Err(error) => {
                self.events.push(ShellEvent::SaveFailed {
                    id,
                    path,
                    message: error.to_string(),
                });
                Err(ShellError::Save {
                    id,
                    message: error.to_string(),
                })
            }
        }
    }

    /// Saves `id` to `path` and adopts it as the session's path on success.
    ///
    /// A rejected destination — a mismatched extension, say — is a
    /// [`ShellError::Save`] and leaves the tab's path unchanged.
    pub fn save_as(&mut self, id: SessionId, path: impl AsRef<Path>) -> Result<(), ShellError> {
        self.events.clear();
        let path = path.as_ref().to_path_buf();
        let Some(tab) = self.tab_mut(id) else {
            return Err(ShellError::UnknownSession { id });
        };
        match tab.session_mut().save_as(&path) {
            Ok(()) => {
                self.events.push(ShellEvent::SaveCompleted {
                    id,
                    path: path.clone(),
                    in_place: false,
                });
                self.recent.add(&path);
                Ok(())
            }
            Err(error) => {
                self.events.push(ShellEvent::SaveFailed {
                    id,
                    path,
                    message: error.to_string(),
                });
                Err(ShellError::Save {
                    id,
                    message: error.to_string(),
                })
            }
        }
    }

    /// Reloads `id` from disk, discarding unsaved edits.
    ///
    /// The shell does not ask for confirmation here: [`Shell::close`] is the
    /// policy for unsaved work, and revert is an explicit request. A failed
    /// reload leaves the tab and its edits untouched.
    pub fn revert(&mut self, id: SessionId) -> Result<(), ShellError> {
        self.events.clear();
        let Some(tab) = self.tab_mut(id) else {
            return Err(ShellError::UnknownSession { id });
        };
        tab.session_mut()
            .revert()
            .map_err(|error| ShellError::Revert {
                id,
                message: error.to_string(),
            })
    }

    /// Records that `id` was edited, so its dirty indicator is current.
    ///
    /// Editing goes through the format editor, which does not know about the
    /// shell; this is how the shell learns that a tab became dirty.
    pub fn mark_modified(&mut self, id: SessionId) -> Result<(), ShellError> {
        self.events.clear();
        let Some(tab) = self.tab_mut(id) else {
            return Err(ShellError::UnknownSession { id });
        };
        tab.session_mut().mark_modified();
        let modified = tab.is_modified();
        self.events.push(ShellEvent::Modified { id, modified });
        Ok(())
    }

    /// Removes `id` and reports it closed.
    fn remove(&mut self, id: SessionId) {
        self.tabs.retain(|tab| tab.id != id);
        self.events.push(ShellEvent::Closed { id });
    }
}

/// What a shell command can fail with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShellError {
    /// The identity does not name an open tab.
    UnknownSession {
        /// The rejected identity.
        id: SessionId,
    },
    /// The save attempt failed.
    Save {
        /// The tab whose save failed.
        id: SessionId,
        /// The writer's message, verbatim.
        message: String,
    },
    /// The reload attempt failed.
    Revert {
        /// The tab whose reload failed.
        id: SessionId,
        /// The session's message, verbatim.
        message: String,
    },
}

impl fmt::Display for ShellError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownSession { id } => write!(formatter, "{id} is not open"),
            Self::Save { id, message } => write!(formatter, "{id} could not be saved: {message}"),
            Self::Revert { id, message } => {
                write!(formatter, "{id} could not be reloaded: {message}")
            }
        }
    }
}

impl std::error::Error for ShellError {}

/// Maps a session error onto the cause a shell acts on.
fn classify(error: &SessionError) -> OpenFailure {
    match error {
        SessionError::Detect(detect) => match detect {
            tiangong_session::FormatDetectError::LegacyFormat { .. } => OpenFailure::LegacyFormat,
            tiangong_session::FormatDetectError::NotAnOoxmlPackage
            | tiangong_session::FormatDetectError::EmptySource => OpenFailure::NotAPackage,
            tiangong_session::FormatDetectError::CorruptPackage { .. }
            | tiangong_session::FormatDetectError::UnknownContentType { .. } => {
                OpenFailure::CorruptPackage
            }
            tiangong_session::FormatDetectError::Io(_) => OpenFailure::Io,
            // The enum is non-exhaustive: a newer session error must not
            // become a silent success here, so it lands in the catch-all.
            _ => OpenFailure::Other,
        },
        SessionError::Io(_) => OpenFailure::Io,
        _ => OpenFailure::Other,
    }
}
