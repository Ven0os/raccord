//! Subtitle files (.srt / .vtt) parsed into cues; the app turns each cue into a title clip.

#[derive(Clone, Debug, PartialEq)]
pub struct Cue { pub start: f64, pub end: f64, pub text: String }

/// File bytes to text: UTF-8 (with or without BOM), else Windows-1252 read as Latin-1.
pub fn decode(bytes: &[u8]) -> String {
    let s = match std::str::from_utf8(bytes) {
        Ok(s) => s.to_string(),
        Err(_) => bytes.iter().map(|&b| b as char).collect(),
    };
    s.trim_start_matches('\u{feff}').to_string()
}

/// "01:02:03,450", "01:02:03.450" or "02:03.450" to seconds.
fn parse_time(s: &str) -> Option<f64> {
    let s = s.trim().replace(',', ".");
    let parts: Vec<&str> = s.split(':').collect();
    let (h, m, sec) = match parts.as_slice() {
        [h, m, s] => (h.trim().parse::<f64>().ok()?, m.trim().parse::<f64>().ok()?, s.trim().parse::<f64>().ok()?),
        [m, s] => (0.0, m.trim().parse::<f64>().ok()?, s.trim().parse::<f64>().ok()?),
        _ => return None,
    };
    let t = h * 3600.0 + m * 60.0 + sec;
    t.is_finite().then_some(t.max(0.0))
}

/// Removes <i>, </b>, <font ...> and {\an8}-style tags.
fn strip_tags(s: &str) -> String {
    let mut out = String::new();
    let mut depth: Option<char> = None;
    for ch in s.chars() {
        match (depth, ch) {
            (None, '<') => depth = Some('>'),
            (None, '{') => depth = Some('}'),
            (Some(end), c) if c == end => depth = None,
            (Some(_), _) => {}
            (None, c) => out.push(c),
        }
    }
    out.trim().to_string()
}

/// Parses SRT or WebVTT text. Cues are sorted and never overlap (an overlapping cue ends where the next starts).
pub fn parse(text: &str) -> Vec<Cue> {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut cues = vec![];
    for block in text.split("\n\n") {
        let lines: Vec<&str> = block.lines().collect();
        let Some(ti) = lines.iter().position(|l| l.contains("-->")) else { continue };
        let mut it = lines[ti].splitn(2, "-->");
        let (Some(a), Some(b)) = (it.next(), it.next()) else { continue };
        // WebVTT puts settings after the end time ("00:01.000 --> 00:02.000 align:start").
        let b = b.split_whitespace().next().unwrap_or("");
        let (Some(start), Some(end)) = (parse_time(a), parse_time(b)) else { continue };
        let body: Vec<String> = lines[ti + 1..].iter().map(|l| strip_tags(l)).filter(|l| !l.is_empty()).collect();
        if body.is_empty() || end <= start { continue; }
        cues.push(Cue { start, end, text: body.join("\n") });
    }
    cues.sort_by(|a, b| a.start.total_cmp(&b.start));
    for i in 0..cues.len().saturating_sub(1) {
        let next = cues[i + 1].start;
        if cues[i].end > next { cues[i].end = next; }
    }
    cues.retain(|c| c.end - c.start > 0.01);
    cues
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn srt() {
        let s = "\u{feff}1\r\n00:00:01,000 --> 00:00:02,500\r\n<i>Bonjour</i> à tous\r\n\r\n2\r\n00:00:02,000 --> 00:00:04,000\r\n{\\an8}Deux\r\nlignes\r\n\r\n3\r\n00:00:05,000 --> 00:00:04,000\r\nmauvais\r\n";
        let c = parse(&decode(s.as_bytes()));
        assert_eq!(c.len(), 2);
        assert_eq!(c[0], Cue { start: 1.0, end: 2.0, text: "Bonjour à tous".into() }); // clipped to the next cue
        assert_eq!(c[1].text, "Deux\nlignes");
        assert_eq!(c[1].end, 4.0);
    }

    #[test]
    fn vtt_and_latin1() {
        let s = "WEBVTT\n\n00:01.500 --> 00:03.000 align:start\nSalut\n";
        assert_eq!(parse(s), vec![Cue { start: 1.5, end: 3.0, text: "Salut".into() }]);
        assert_eq!(decode(&[0x63, 0x61, 0x66, 0xE9]), "café");
        assert_eq!(parse_time("01:00:00,250"), Some(3600.25));
        assert_eq!(parse_time("abc"), None);
    }
}
