fn strip_marker(line: &str) -> String {
    let line = line.trim_start_matches('#').trim_start();
    let digits = line.bytes().take_while(u8::is_ascii_digit).count();
    if digits > 0 {
        if let Some(rest) = line[digits..].strip_prefix(". ") {
            return format!("{}、{}", &line[..digits], rest.trim_start());
        }
    }
    line.strip_prefix("- ")
        .or_else(|| line.strip_prefix("* "))
        .unwrap_or(line)
        .into()
}

fn drive_path(s: &str) -> bool {
    s.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
        && matches!(s.as_bytes().get(1..3), Some(b":\\") | Some(b":/"))
}

fn clean_line(line: &str) -> String {
    let mut s = line;
    let mut out = String::new();
    while let Some(ch) = s.chars().next() {
        if ch == '[' {
            if let Some((label, url)) = s[1..].split_once("](") {
                if let Some((_, rest)) = url.split_once(')') {
                    out.push_str(label);
                    s = rest;
                    continue;
                }
            }
        }
        if matches!(ch, '"' | '`' | '\'') {
            if let Some((path, rest)) = s[1..].split_once(ch) {
                if drive_path(path) || path.starts_with('/') {
                    s = rest;
                    continue;
                }
            }
        }
        let bytes = s.as_bytes();
        let unix = ch == '/'
            && bytes.get(1).is_some_and(u8::is_ascii_alphabetic)
            && !out.ends_with(|c: char| c.is_ascii_alphanumeric());
        if drive_path(s)
            || unix
            || s.get(..7)
                .is_some_and(|x| x.eq_ignore_ascii_case("http://"))
            || s.get(..8)
                .is_some_and(|x| x.eq_ignore_ascii_case("https://"))
        {
            let end = s
                .find(|c: char| c.is_whitespace() || "。，、！？；：）】)>\"'`".contains(c))
                .unwrap_or(s.len());
            s = &s[end..];
            continue;
        }
        if ch != '`' {
            out.push(ch);
        }
        s = &s[ch.len_utf8()..];
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn polish_for_speech(text: &str) -> String {
    let plain = text
        .split("```")
        .step_by(2)
        .collect::<Vec<_>>()
        .join("\n")
        .replace("**", "");
    plain
        .lines()
        .map(|line| clean_line(&strip_marker(line.trim())))
        .filter(|line| line.chars().any(char::is_alphanumeric))
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn split_cn_sentences(text: &str) -> Vec<String> {
    let mut result = Vec::new();
    for line in text.lines() {
        let mut part = String::new();
        let mut ended = false;
        let mut chars = line.chars().peekable();
        while let Some(c) = chars.next() {
            let terminal = "。！？；!?;".contains(c)
                || (c == '.' && !chars.peek().is_some_and(char::is_ascii_alphanumeric));
            if ended && !terminal && !"”’\"）】".contains(c) {
                if !part.trim().is_empty() {
                    result.push(part.trim().to_owned());
                }
                part.clear();
                ended = false;
            }
            part.push(c);
            ended |= terminal;
        }
        if !part.trim().is_empty() {
            result.push(part.trim().to_owned());
        }
    }
    result
}

#[test]
fn polish() {
    let s="# **检查**  [驱动](https://a)\n```rust\nfn main() {}\n```\n1. 打开 `Jarvis`\nC:\\foo\\bar /usr/local/test https://abc.cn。";
    assert_eq!(polish_for_speech(s), "检查 驱动\n1、打开 Jarvis");
    assert_eq!(
        polish_for_speech(r#"打开 "C:\Program Files\app" 和 `/usr/share/my app`。"#),
        "打开 和 。"
    );
    assert_eq!(polish_for_speech(" ```hidden```  https://a "), "");
}

#[test]
fn split() {
    assert!(split_cn_sentences(" \n\r\n").is_empty());
    assert_eq!(
        split_cn_sentences("好！？走；\n看 3.14。Hello! OK. Done?"),
        ["好！？", "走；", "看 3.14。", "Hello!", "OK.", "Done?"]
    );
    let long = "测".repeat(10000);
    assert_eq!(split_cn_sentences(&long), [long]);
}
