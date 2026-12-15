//! Mark spans against the original string, including overlapping credentials.
//! The gateway also masks short opaque tokens for backwards compatibility.
const MASK: &str = "[REDACTED_SECRET]";

fn separator(c: char) -> bool {
    c.is_whitespace() || c == '-'
}

fn configured(text: &str, keys: &[&str], mask: &mut [bool]) {
    // Map each retained UTF-8 byte back to its original position. Matches are
    // always complete UTF-8 strings, so their edges cannot split a scalar.
    if keys.iter().all(|k| k.is_empty()) {
        return;
    }
    let mut flat = String::new();
    let mut offsets = Vec::new();
    for (i, c) in text.char_indices().filter(|(_, c)| !separator(*c)) {
        flat.push(c);
        offsets.extend(i..i + c.len_utf8());
    }
    for key in keys.iter().map(|k| k.trim()).filter(|k| !k.is_empty()) {
        for (i, _) in text.match_indices(key) {
            mask[i..i + key.len()].fill(true)
        }
        let needle: String = key.chars().filter(|c| !separator(*c)).collect();
        if needle.is_empty() {
            continue;
        }
        let mut from = 0;
        while let Some(i) = flat[from..].find(&needle) {
            let start = from + i;
            mask[offsets[start]..=offsets[start + needle.len() - 1]].fill(true);
            from = start + needle.chars().next().unwrap().len_utf8();
        }
    }
}

fn prefix(s: &str) -> Option<(usize, usize)> {
    let rest = match s.as_bytes().first()? {
        b's' => s[1..]
            .trim_start_matches(separator)
            .strip_prefix('k')?
            .trim_start()
            .strip_prefix('-')?,
        b'j' => s[1..]
            .trim_start_matches(separator)
            .strip_prefix('g')?
            .trim_start_matches(separator)
            .strip_prefix(['a', 'v'])?
            .trim_start_matches(separator)
            .strip_prefix('_')?,
        _ => return None,
    };
    let min = if s.starts_with('s') { 12 } else { 16 };
    Some((s.len() - rest.len(), min))
}

fn token(s: &str) -> &str {
    &s[..s
        .bytes()
        .take_while(|b| b.is_ascii_alphanumeric() || b"-._~+/=".contains(b))
        .count()]
}

fn header(s: &str) -> Option<(usize, usize)> {
    if let Some(tail) = s
        .strip_prefix("bearer")
        .filter(|s| s.starts_with(char::is_whitespace))
    {
        return Some((s.len() - tail.trim_start().len(), 8));
    }
    let tail = s
        .strip_prefix("x-api-key")
        .or_else(|| s.strip_prefix("x-admin-key"))?
        .trim_start()
        .strip_prefix(':')?
        .trim_start();
    Some((s.len() - tail.len(), 1))
}

pub(crate) fn redact(text: &str, keys: &[&str], gateway: bool) -> String {
    redact_from(text, keys, gateway, 0)
}

// Include recently forwarded fragments in matching, emit only the new suffix.
pub(crate) fn redact_from(text: &str, keys: &[&str], gateway: bool, offset: usize) -> String {
    let mut mask = vec![false; text.len()];
    configured(text, keys, &mut mask);
    let lower = text.to_ascii_lowercase();
    let mut skip = 0;
    for (i, _) in lower.char_indices() {
        if i < skip {
            continue;
        }
        let tail = &lower[i..];
        if let Some((start, min)) = header(tail) {
            let value = token(&tail[start..]);
            if value.len() >= min || (gateway && !value.is_empty()) {
                mask[i..i + start + value.len()].fill(true);
            }
        }
        let Some((start, min)) = prefix(tail) else {
            continue;
        };
        let mut rest = tail[start..].trim_start();
        let mut count = 0;
        let mut end = 0;
        let mut split = false;
        // A complete token followed by a short prose word ("done") ends the
        // candidate. Never merge a second credential into the same mask.
        loop {
            let part = token(rest);
            if part.is_empty()
                || (count > 0
                    && (prefix(rest).is_some()
                        || header(rest).is_some()
                        || (count >= min
                            && !split
                            && part.len() < 8
                            && part.bytes().all(|b| b.is_ascii_alphabetic()))))
            {
                break;
            }
            split |= count > 0;
            count += part.len();
            end = tail.len() - rest.len() + part.len();
            rest = tail[end..].trim_start();
        }
        if count >= min || (gateway && count > 0) {
            mask[i..i + end].fill(true);
            skip = i + end;
        }
    }
    let mut out = String::with_capacity(text.len());
    let mut hiding = false;
    for (i, c) in text[offset..].char_indices() {
        if !mask[i + offset] {
            out.push(c)
        } else if !hiding {
            out.push_str(MASK)
        }
        hiding = mask[i];
    }
    out
}
