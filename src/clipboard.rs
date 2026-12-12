//! System clipboard writes through NSPasteboard, in process. Replaces the old osascript
//! round trip, which failed silently from the app bundle.

use objc2::runtime::ProtocolObject;
use objc2_app_kit::{
    NSPasteboard, NSPasteboardTypePNG, NSPasteboardTypeString, NSPasteboardWriting,
};
use objc2_foundation::{NSArray, NSData, NSString, NSURL};
use std::path::{Path, PathBuf};

#[derive(Debug)]
pub enum ClipboardError {
    Read {
        path: PathBuf,
        source: std::io::Error,
    },
    Rejected {
        what: &'static str,
    },
}

impl std::fmt::Display for ClipboardError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ClipboardError::Read { path, source } => write!(
                f,
                "Could not read {} to copy it: {source}. The capture itself is unchanged.",
                path.display()
            ),
            ClipboardError::Rejected { what } => write!(
                f,
                "macOS refused the {what} on the clipboard. Try again; the capture is unchanged."
            ),
        }
    }
}

impl std::error::Error for ClipboardError {}

/// Put plain text on the clipboard.
pub fn copy_string(text: &str) -> Result<(), ClipboardError> {
    let pb = NSPasteboard::generalPasteboard();
    pb.clearContents();
    // SAFETY: NSPasteboardTypeString is an immutable AppKit constant.
    let ok = pb.setString_forType(&NSString::from_str(text), unsafe { NSPasteboardTypeString });
    if ok {
        Ok(())
    } else {
        Err(ClipboardError::Rejected { what: "text" })
    }
}

/// Put PNG image data on the clipboard so it pastes as a picture.
pub fn copy_png(png: &Path) -> Result<(), ClipboardError> {
    let bytes = std::fs::read(png).map_err(|source| ClipboardError::Read {
        path: png.to_path_buf(),
        source,
    })?;
    copy_png_bytes(&bytes)
}

pub fn copy_png_bytes(bytes: &[u8]) -> Result<(), ClipboardError> {
    let data = NSData::with_bytes(bytes);
    let pb = NSPasteboard::generalPasteboard();
    pb.clearContents();
    // SAFETY: NSPasteboardTypePNG is an immutable AppKit constant.
    let ok = pb.setData_forType(Some(&data), unsafe { NSPasteboardTypePNG });
    if ok {
        Ok(())
    } else {
        Err(ClipboardError::Rejected { what: "image" })
    }
}

/// Put a file reference on the clipboard so it pastes as a file in Finder, Mail, Slack…
pub fn copy_file(path: &Path) -> Result<(), ClipboardError> {
    if let Err(source) = std::fs::metadata(path) {
        return Err(ClipboardError::Read {
            path: path.to_path_buf(),
            source,
        });
    }
    let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
    let item: objc2::rc::Retained<ProtocolObject<dyn NSPasteboardWriting>> =
        ProtocolObject::from_retained(url);
    let pb = NSPasteboard::generalPasteboard();
    pb.clearContents();
    if pb.writeObjects(&NSArray::from_retained_slice(&[item])) {
        Ok(())
    } else {
        Err(ClipboardError::Rejected { what: "file" })
    }
}
