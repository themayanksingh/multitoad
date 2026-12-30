//! Reads the text selected in another app and replaces it (macOS).
//!
//! Native controls go through Accessibility. Browsers and custom editors that
//! don't expose their selection go through Copy and Paste instead. Both check
//! that the same text is still selected before replacing it, because the user
//! can click elsewhere while the AI provider answers.
//!
//! Blocking: call from a worker thread, never the main thread.

use std::ffi::c_void;
use std::ptr::NonNull;
use std::thread::sleep;
use std::time::Duration;

use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_app_kit::{
    NSPasteboard, NSPasteboardItem, NSPasteboardTypeString, NSPasteboardWriting, NSWorkspace,
};
use objc2_core_foundation::{CFRange, CFRetained, CFString, CFType};
use objc2_core_graphics::{
    CGEvent, CGEventFlags, CGEventSource, CGEventSourceStateID, CGEventTapLocation,
};
use objc2_foundation::{NSArray, NSData, NSString};

type AxError = i32;
const AX_SUCCESS: AxError = 0;
/// `kAXValueTypeCFRange`
const AX_VALUE_CF_RANGE: u32 = 4;

const KEY_C: u16 = 0x08;
const KEY_V: u16 = 0x09;
const PASTE_WAIT: Duration = Duration::from_millis(300);

#[link(name = "ApplicationServices", kind = "framework")]
extern "C" {
    fn AXIsProcessTrusted() -> u8;
    fn AXUIElementCreateApplication(pid: i32) -> *mut CFType;
    fn AXUIElementGetTypeID() -> usize;
    fn AXUIElementSetMessagingTimeout(element: &CFType, seconds: f32) -> AxError;
    fn AXUIElementCopyAttributeValue(
        element: &CFType,
        attribute: &CFString,
        value: *mut *mut CFType,
    ) -> AxError;
    fn AXUIElementSetAttributeValue(
        element: &CFType,
        attribute: &CFString,
        value: &CFType,
    ) -> AxError;
    fn AXUIElementIsAttributeSettable(
        element: &CFType,
        attribute: &CFString,
        settable: *mut u8,
    ) -> AxError;
    fn AXValueCreate(value_type: u32, value: *const c_void) -> *mut CFType;
    fn AXValueGetTypeID() -> usize;
    fn AXValueGetValue(value: &CFType, value_type: u32, out: *mut c_void) -> u8;
    fn CFGetTypeID(value: &CFType) -> usize;
}

pub enum Capture {
    Selection(Selection),
    /// The front app has nothing selected.
    NoSelection,
    /// No Accessibility permission, or our own window is in front.
    Unavailable,
}

pub struct Selection {
    pub text: String,
    pid: i32,
    source: Source,
}

enum Source {
    Accessibility {
        element: CFRetained<CFType>,
        range: CFRange,
    },
    Clipboard,
}

// SAFETY: AXUIElement is an immutable, reference-counted handle, and the
// Accessibility API may be called from any thread.
unsafe impl Send for Selection {}

pub fn capture() -> Capture {
    let Some(pid) = frontmost_pid().filter(|pid| *pid != std::process::id() as i32) else {
        return Capture::Unavailable;
    };
    if unsafe { AXIsProcessTrusted() } == 0 {
        return Capture::Unavailable;
    }

    if let Some(element) = focused_element(pid) {
        if let Some(range) = selected_range(&element) {
            if range.length <= 0 {
                return Capture::NoSelection;
            }
            if let Some(text) =
                string_attribute(&element, "AXSelectedText").filter(|text| !text.trim().is_empty())
            {
                return Capture::Selection(Selection {
                    text,
                    pid,
                    source: Source::Accessibility { element, range },
                });
            }
        }
    }

    let clipboard = ClipboardSnapshot::take();
    let copied = copy_selection(pid).filter(|text| !text.trim().is_empty());
    clipboard.restore();
    match copied {
        Some(text) => Capture::Selection(Selection {
            text,
            pid,
            source: Source::Clipboard,
        }),
        None => Capture::NoSelection,
    }
}

/// Puts `replacement` where the selection was. False when the selection has
/// changed or the app didn't accept it; nothing else was edited in that case.
pub fn replace(selection: &Selection, replacement: &str) -> bool {
    if frontmost_pid() != Some(selection.pid) {
        return false;
    }
    match &selection.source {
        Source::Accessibility { element, range } => {
            replace_through_accessibility(selection, element, *range, replacement)
        }
        Source::Clipboard => {
            let clipboard = ClipboardSnapshot::take();
            let unchanged = copy_selection(selection.pid).as_deref() == Some(&*selection.text)
                && frontmost_pid() == Some(selection.pid);
            if !unchanged {
                clipboard.restore();
                return false;
            }
            let ours = set_clipboard(replacement);
            press_command(KEY_V);
            // Slow apps read the clipboard late; restoring it too early pastes the old one.
            sleep(PASTE_WAIT);
            if NSPasteboard::generalPasteboard().changeCount() != ours {
                // The person copied something meanwhile, and that is theirs to keep.
                return true;
            }

            // A read-only page takes Copy but ignores Paste. If the original is
            // still selected, nothing was replaced.
            let after = copy_selection(selection.pid);
            clipboard.restore();
            after.as_deref() != Some(&*selection.text)
        }
    }
}

fn replace_through_accessibility(
    selection: &Selection,
    element: &CFRetained<CFType>,
    range: CFRange,
    replacement: &str,
) -> bool {
    let Some(focused) = focused_element(selection.pid) else {
        return false;
    };
    let same_place = focused == *element
        && selected_range(&focused)
            .is_some_and(|now| now.location == range.location && now.length == range.length)
        && string_attribute(&focused, "AXSelectedText").as_deref() == Some(&*selection.text);
    if !same_place {
        return false;
    }

    let value = CFString::from_str(replacement);
    if set_attribute(&focused, "AXSelectedText", &value) {
        return true;
    }

    let Some(updated) = string_attribute(&focused, "AXValue")
        .and_then(|full| splice_utf16(&full, range, &selection.text, replacement))
    else {
        return false;
    };
    if !set_attribute(&focused, "AXValue", &CFString::from_str(&updated)) {
        return false;
    }

    let caret = CFRange {
        location: range.location + replacement.encode_utf16().count() as isize,
        length: 0,
    };
    // SAFETY: `caret` is a CFRange, as the type constant says; Create rule.
    let caret = unsafe {
        NonNull::new(AXValueCreate(AX_VALUE_CF_RANGE, (&raw const caret).cast()))
            .map(|value| CFRetained::from_raw(value))
    };
    if let Some(caret) = caret {
        set_attribute(&focused, "AXSelectedTextRange", &caret);
    }
    true
}

/// Replaces `range` (UTF-16 units, as macOS counts) of `full`. None unless the
/// range really holds `expected`.
fn splice_utf16(full: &str, range: CFRange, expected: &str, replacement: &str) -> Option<String> {
    let units: Vec<u16> = full.encode_utf16().collect();
    let start = usize::try_from(range.location).ok()?;
    let end = start.checked_add(usize::try_from(range.length).ok()?)?;
    if String::from_utf16(units.get(start..end)?).ok()? != expected {
        return None;
    }
    Some(format!(
        "{}{replacement}{}",
        String::from_utf16(&units[..start]).ok()?,
        String::from_utf16(&units[end..]).ok()?
    ))
}

fn frontmost_pid() -> Option<i32> {
    NSWorkspace::sharedWorkspace()
        .frontmostApplication()
        .map(|app| app.processIdentifier())
}

fn focused_element(pid: i32) -> Option<CFRetained<CFType>> {
    // SAFETY: Create rule; the application element is a CFType.
    let app = unsafe { CFRetained::from_raw(NonNull::new(AXUIElementCreateApplication(pid))?) };
    // A hung app must not hold us for the 6 second default.
    unsafe { AXUIElementSetMessagingTimeout(&app, 1.5) };
    attribute(&app, "AXFocusedUIElement")
        .filter(|value| unsafe { CFGetTypeID(value) == AXUIElementGetTypeID() })
}

fn attribute(element: &CFType, name: &str) -> Option<CFRetained<CFType>> {
    let mut value: *mut CFType = std::ptr::null_mut();
    // SAFETY: valid element and out pointer; on success the value is ours.
    unsafe {
        if AXUIElementCopyAttributeValue(element, &CFString::from_str(name), &mut value)
            != AX_SUCCESS
        {
            return None;
        }
        NonNull::new(value).map(|value| CFRetained::from_raw(value))
    }
}

fn string_attribute(element: &CFType, name: &str) -> Option<String> {
    Some(
        attribute(element, name)?
            .downcast_ref::<CFString>()?
            .to_string(),
    )
}

fn selected_range(element: &CFType) -> Option<CFRange> {
    let value = attribute(element, "AXSelectedTextRange")?;
    let mut range = CFRange {
        location: 0,
        length: 0,
    };
    // SAFETY: the type is checked before the value is read as a CFRange.
    let read = unsafe {
        CFGetTypeID(&value) == AXValueGetTypeID()
            && AXValueGetValue(&value, AX_VALUE_CF_RANGE, (&raw mut range).cast()) != 0
    };
    read.then_some(range)
}

fn set_attribute(element: &CFType, name: &str, value: &CFType) -> bool {
    let name = CFString::from_str(name);
    let mut settable = 0u8;
    // SAFETY: valid element, name, value and out pointer.
    unsafe {
        AXUIElementIsAttributeSettable(element, &name, &mut settable) == AX_SUCCESS
            && settable != 0
            && AXUIElementSetAttributeValue(element, &name, value) == AX_SUCCESS
    }
}

/// Presses Command+C and returns what the app copied. Leaves the clipboard
/// changed. None when nothing was copied or another app came to the front.
fn copy_selection(pid: i32) -> Option<String> {
    if frontmost_pid() != Some(pid) {
        return None;
    }
    let board = NSPasteboard::generalPasteboard();
    // Emptied first, so an app that copies nothing can't look like it did.
    let before = board.clearContents();
    press_command(KEY_C);

    // Chromium and Electron copy late, so poll instead of guessing one delay.
    for _ in 0..20 {
        sleep(Duration::from_millis(25));
        if board.changeCount() != before {
            break;
        }
    }
    if board.changeCount() == before || frontmost_pid() != Some(pid) {
        return None;
    }
    board
        .stringForType(unsafe { NSPasteboardTypeString })
        .map(|text| text.to_string())
}

/// Which change of the clipboard this was.
fn set_clipboard(text: &str) -> isize {
    let board = NSPasteboard::generalPasteboard();
    board.clearContents();
    board.setString_forType(&NSString::from_str(text), unsafe { NSPasteboardTypeString });
    board.changeCount()
}

/// The flags are set outright, so keys still held from the shortcut (Option)
/// don't change what the other app receives.
fn press_command(key: u16) {
    let source = CGEventSource::new(CGEventSourceStateID::HIDSystemState);
    for down in [true, false] {
        let event = CGEvent::new_keyboard_event(source.as_deref(), key, down);
        CGEvent::set_flags(event.as_deref(), CGEventFlags::MaskCommand);
        CGEvent::post(CGEventTapLocation::HIDEventTap, event.as_deref());
    }
}

/// Everything on the clipboard, in every format, so fixing text leaves it as it was.
struct ClipboardSnapshot(Vec<Vec<(Retained<NSString>, Retained<NSData>)>>);

impl ClipboardSnapshot {
    fn take() -> Self {
        let items = NSPasteboard::generalPasteboard().pasteboardItems();
        Self(
            items
                .iter()
                .flat_map(|items| items.iter())
                .map(|item| {
                    item.types()
                        .iter()
                        .filter_map(|kind| item.dataForType(&kind).map(|data| (kind, data)))
                        .collect()
                })
                .collect(),
        )
    }

    fn restore(self) {
        let board = NSPasteboard::generalPasteboard();
        board.clearContents();
        let items: Vec<Retained<ProtocolObject<dyn NSPasteboardWriting>>> = self
            .0
            .into_iter()
            .map(|formats| {
                let item = NSPasteboardItem::new();
                for (kind, data) in formats {
                    item.setData_forType(&data, &kind);
                }
                ProtocolObject::from_retained(item)
            })
            .collect();
        if !items.is_empty() {
            board.writeObjects(&NSArray::from_retained_slice(&items));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn range(location: isize, length: isize) -> CFRange {
        CFRange { location, length }
    }

    #[test]
    fn splice_counts_utf16_units() {
        // The emoji is two UTF-16 units and four UTF-8 bytes.
        assert_eq!(
            splice_utf16("🙂 teh cat", range(3, 3), "teh", "the").as_deref(),
            Some("🙂 the cat")
        );
    }

    #[test]
    fn splice_refuses_a_range_that_moved() {
        assert_eq!(splice_utf16("a teh cat", range(0, 3), "teh", "the"), None);
        assert_eq!(splice_utf16("teh", range(0, 9), "teh", "the"), None);
        assert_eq!(splice_utf16("teh", range(-1, 3), "teh", "the"), None);
        // Half an emoji is not a place to cut.
        assert_eq!(splice_utf16("🙂", range(1, 1), "x", "y"), None);
    }
}
