//! Reading text and QR codes in a picture. Apple's Vision does it on this Mac, without the internet.

use anyhow::{anyhow, Result};
use objc2::rc::Retained;
use objc2::AnyThread;
use objc2_foundation::{NSArray, NSDictionary};
use objc2_vision::{
    VNDetectBarcodesRequest, VNImageRequestHandler, VNRecognizeTextRequest, VNRequest, VNRequestTextRecognitionLevel,
};

use super::{Picture, Rect};

#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub text: String,
    /// In picture pixels.
    pub at: Rect,
}

#[derive(Debug, Default)]
pub struct Found {
    pub lines: Vec<Line>,
    /// What the QR and bar codes say.
    pub codes: Vec<String>,
}

/// Blocks for up to a few seconds, so call it off the main thread.
pub fn read(p: &Picture) -> Result<Found> {
    // Vision misses letters below about 20 pixels, so a 1x picture is read enlarged.
    let larger;
    let shown = if p.scale < 1.5 && p.width.max(p.height) < 4000 {
        larger = p.resized(p.width * 2, p.height * 2, 2.0)?;
        &larger
    } else {
        p
    };
    let image = shown.to_cg()?;
    let texts = VNRecognizeTextRequest::new();
    texts.setRecognitionLevel(VNRequestTextRecognitionLevel::Accurate);
    texts.setUsesLanguageCorrection(true);
    texts.setAutomaticallyDetectsLanguage(true);
    // SAFETY: plain calls on objects made here; the options are empty.
    let (codes, handler) = unsafe {
        let options = NSDictionary::new();
        (
            VNDetectBarcodesRequest::new(),
            VNImageRequestHandler::initWithCGImage_options(VNImageRequestHandler::alloc(), &image, &options),
        )
    };
    let (a, b): (Retained<VNRequest>, Retained<VNRequest>) =
        (Retained::into_super(Retained::into_super(texts.clone())), Retained::into_super(Retained::into_super(codes.clone())));
    handler
        .performRequests_error(&NSArray::from_retained_slice(&[a, b]))
        .map_err(|e| anyhow!("The text could not be read: {}", e.localizedDescription()))?;
    let (w, h) = (f64::from(p.width), f64::from(p.height));
    let mut found = Found::default();
    for seen in texts.results().iter().flat_map(|all| all.iter()) {
        let Some(best) = seen.topCandidates(1).firstObject() else { continue };
        // SAFETY: a plain property.
        let r = Rect::from_cg(unsafe { seen.boundingBox() });
        // Vision counts from the bottom left, in parts of the whole.
        let at = Rect::new(r.x * w, (1.0 - r.y - r.h) * h, r.w * w, r.h * h);
        found.lines.push(Line { text: best.string().to_string(), at });
    }
    // SAFETY: plain properties.
    let codes = unsafe { codes.results() };
    for code in codes.iter().flat_map(|all| all.iter()) {
        // SAFETY: a plain property.
        if let Some(words) = unsafe { code.payloadStringValue() } {
            let words = words.to_string();
            // The same code is often found twice.
            if !found.codes.contains(&words) {
                found.codes.push(words);
            }
        }
    }
    Ok(found)
}

/// The text in reading order. `join` puts lines a column broke back together.
pub fn text(found: &Found, join: bool) -> String {
    let mut lines = found.lines.clone();
    lines.sort_by(|a, b| a.at.y.total_cmp(&b.at.y));
    // Pieces side by side are one row.
    let mut rows: Vec<Vec<Line>> = Vec::new();
    for line in lines {
        let middle = line.at.y + line.at.h / 2.0;
        match rows.last_mut() {
            Some(row) if middle < row[0].at.bottom() && middle > row[0].at.y => row.push(line),
            _ => rows.push(vec![line]),
        }
    }
    let mut out = String::new();
    let mut last: Option<Rect> = None;
    for mut row in rows {
        row.sort_by(|a, b| a.at.x.total_cmp(&b.at.x));
        let words = row.iter().map(|l| l.text.trim()).collect::<Vec<_>>().join(" ");
        let at = row[0].at;
        if let Some(last) = last {
            let far = at.y - last.bottom() > last.h * 0.9;
            if !join {
                out.push('\n');
            } else if far {
                out.push_str("\n\n");
            } else if out.ends_with('-') && words.starts_with(char::is_lowercase) {
                out.pop();
            } else {
                out.push(' ');
            }
        }
        out.push_str(&words);
        last = Some(at);
    }
    for code in &found.codes {
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(code);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(text: &str, x: f64, y: f64) -> Line {
        Line { text: text.into(), at: Rect::new(x, y, 100.0, 20.0) }
    }

    #[test]
    fn text_comes_in_reading_order() {
        let mut f = Found {
            lines: vec![line("two", 200.0, 3.0), line("three", 0.0, 24.0), line("one", 0.0, 0.0), line("Four", 0.0, 80.0)],
            codes: vec!["https://example.com".into()],
        };
        assert_eq!(text(&f, false), "one two\nthree\nFour\nhttps://example.com");
        f.codes.clear();
        assert_eq!(text(&f, true), "one two three\n\nFour");
        f.lines = vec![line("a broken-", 0.0, 0.0), line("up word", 0.0, 22.0)];
        assert_eq!(text(&f, true), "a brokenup word");
        assert_eq!(text(&Found::default(), true), "");
    }

    #[test]
    fn reads_drawn_text_at_the_right_place() {
        use super::super::doc::{tests::*, Kind, TextLook};
        let mut d = doc(600, 200);
        let mut m = mark(Kind::Text { at: [40.0, 60.0], text: "Invoice 2048".into(), look: TextLook::Plain });
        (m.size, m.color) = (30.0, [0, 0, 0, 255]);
        d.add(m);
        let found = read(&super::super::draw::export(&d).unwrap()).unwrap();
        assert_eq!(text(&found, false), "Invoice 2048");
        let at = found.lines[0].at;
        assert!((at.x - 40.0).abs() < 15.0 && at.y > 45.0 && at.bottom() < 120.0, "{at:?}");
    }

    #[test]
    fn hidden_text_cannot_be_read_even_at_the_weakest() {
        use super::super::doc::{tests::*, Hide, Kind, TextLook};
        for how in [None, Some(Hide::Blur), Some(Hide::Pixels)] {
            let mut d = doc(600, 100);
            let mut m = mark(Kind::Text { at: [40.0, 40.0], text: "Invoice 2048".into(), look: TextLook::Plain });
            (m.size, m.color) = (16.0, [0, 0, 0, 255]);
            d.add(m);
            if let Some(how) = how {
                let rect = Rect::new(30.0, 30.0, 200.0, 40.0);
                d.add(mark(Kind::Hide { rect, how, strength: 1, words: vec![] }));
            }
            let seen = text(&read(&super::super::draw::export(&d).unwrap()).unwrap(), false);
            assert_eq!(seen.contains("Invoice") || seen.contains("2048"), how.is_none(), "{how:?}: {seen}");
        }
    }
}
