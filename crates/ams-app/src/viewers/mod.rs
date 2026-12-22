//! Editor tabs that show a file instead of editing its text: PDF pages, audio/video and bytes.

pub mod hex;
pub mod markdown;
pub mod media;
pub mod pdf;

use crate::theme::AppTheme;

/// What a non-text editor tab shows.
pub enum Viewer {
    Hex(hex::HexView),
    Pdf(pdf::PdfView),
    /// A player, and the temporary copy it plays when the file is remote (removed on close).
    Media(media::MediaView, #[allow(dead_code)] Option<TempCopy>),
}

impl Viewer {
    pub fn show(&mut self, ui: &mut egui::Ui, theme: &AppTheme) {
        match self {
            Viewer::Hex(v) => v.show(ui, theme),
            Viewer::Pdf(v) => v.show(ui, theme),
            Viewer::Media(v, _) => v.show(ui, theme),
        }
    }

    pub fn status(&self) -> String {
        match self {
            Viewer::Hex(v) => v.status(),
            Viewer::Pdf(v) => v.status(),
            Viewer::Media(v, _) => v.status(),
        }
    }

    /// The label at the left of the status bar.
    pub fn kind(&self) -> &'static str {
        match self {
            Viewer::Hex(_) => "Binary",
            Viewer::Pdf(_) => "PDF",
            Viewer::Media(..) => "Media",
        }
    }
}

/// A downloaded copy of a remote file, deleted when the tab that plays it closes.
pub struct TempCopy(pub std::path::PathBuf);

impl Drop for TempCopy {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Where remote media is downloaded to play. Emptied at startup.
pub fn temp_dir() -> std::path::PathBuf {
    std::env::temp_dir().join("ams-term-preview")
}

/// Files the editor shows with Windows' PDF engine.
pub fn is_pdf(name: &str) -> bool {
    name.to_ascii_lowercase().ends_with(".pdf")
}

/// Audio and video Media Foundation plays on Windows 10/11.
pub fn is_media(name: &str) -> bool {
    const EXT: &[&str] = &[
        "mp4", "m4v", "mov", "mkv", "webm", "avi", "wmv", "3gp", "mpg", "mpeg", "ts", "mts", "m2ts",
        "mp3", "wav", "m4a", "aac", "flac", "wma", "ogg", "oga", "opus", "aiff", "aif",
    ];
    let lower = name.to_ascii_lowercase();
    lower.rsplit_once('.').is_some_and(|(_, ext)| EXT.contains(&ext))
}
