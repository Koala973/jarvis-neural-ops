use std::{collections::BTreeMap, fs, path::Path, time::SystemTime};

#[derive(Default)]
pub struct HotwordCorrector {
    stamp: Option<(SystemTime, u64)>,
    rules: Vec<(String, String)>,
}

impl HotwordCorrector {
    fn reload(&mut self, path: &Path) {
        let stamp = fs::metadata(path)
            .ok()
            .and_then(|m| Some((m.modified().ok()?, m.len())));
        if !self.rules.is_empty() && stamp == self.stamp {
            return;
        }
        let mut map: BTreeMap<String, String> = [
            ("贾维斯", "Jarvis"),
            ("贾维丝", "Jarvis"),
            ("斯坦拜", "Standby"),
            ("电源方按", "电源方案"),
            ("显卡驱动程式", "显卡驱动程序"),
            ("显卡驱冻", "显卡驱动"),
            ("注册标", "注册表"),
        ]
        .into_iter()
        .map(|(a, b)| (a.into(), b.into()))
        .collect();
        if stamp.is_some() {
            match fs::read(path)
                .ok()
                .and_then(|v| serde_json::from_slice::<BTreeMap<String, String>>(&v).ok())
            {
                Some(custom) => map.extend(custom),
                None if !self.rules.is_empty() => return, // Keep last valid rules during a partial save.
                None => {}
            }
        }
        self.rules = map.into_iter().filter(|(k, _)| !k.is_empty()).collect();
        self.rules.sort_by_key(|(k, _)| std::cmp::Reverse(k.len()));
        self.stamp = stamp;
    }

    pub fn correct(&mut self, dir: &Path, mut text: &str) -> (String, usize) {
        self.reload(&dir.join("hotwords.json"));
        let mut corrected = String::new();
        let mut count = 0;
        while let Some(first) = text.chars().next() {
            if let Some((key, value)) = self.rules.iter().find(|(key, _)| text.starts_with(key)) {
                corrected.push_str(value);
                count += usize::from(key != value);
                text = &text[key.len()..];
            } else {
                corrected.push(first);
                text = &text[first.len_utf8()..];
            }
        }
        (corrected, count)
    }
}

#[test]
fn longest_reload() {
    let dir = std::env::temp_dir().join(format!("jarvis-hot-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let file = dir.join("hotwords.json");
    let mut h = HotwordCorrector::default();
    fs::write(&file, r#"{"":"x","显卡":"A","显卡驱动":"B","B":"C"}"#).unwrap();
    assert_eq!(
        h.correct(&dir, "显卡驱动显卡贾维斯"),
        ("BAJarvis".into(), 3)
    );
    fs::write(&file, r#"{"":"x","显卡":"A","显卡驱动":"D","B":"C"}"#).unwrap();
    fs::File::options()
        .write(true)
        .open(&file)
        .unwrap()
        .set_modified(SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(123456))
        .unwrap();
    assert_eq!(h.correct(&dir, "显卡驱动"), ("D".into(), 1));
    fs::remove_file(file).unwrap();
    assert_eq!(h.correct(&dir, "显卡驱动"), ("显卡驱动".into(), 0));
    fs::remove_dir(dir).unwrap();
}
