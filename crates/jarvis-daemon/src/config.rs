use std::{
    env,
    fs::{self, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::Mutex,
};

use jarvis_platform_win::{atomic_rename, protect_user_path, random_bytes};
use jarvis_protocol::JarvisConfig;

use crate::AppResult;

pub struct ConfigStore {
    directory: PathBuf,
    pub current: Mutex<JarvisConfig>,
}

impl ConfigStore {
    pub fn data_dir() -> AppResult<PathBuf> {
        if let Some(directory) = env::var_os("JARVIS_DATA_DIR").filter(|dir| !dir.is_empty()) {
            return Ok(directory.into());
        }
        #[cfg(not(windows))]
        return Ok(jarvis_platform_win::data_dir()?);
        #[cfg(windows)]
        let local = env::var_os("LOCALAPPDATA")
            .filter(|dir| !dir.is_empty())
            .ok_or("LOCALAPPDATA is unavailable")?;
        #[cfg(windows)]
        Ok(PathBuf::from(local).join("Jarvis"))
    }

    pub fn load(directory: PathBuf) -> AppResult<Self> {
        fs::create_dir_all(&directory)?;
        protect_user_path(&directory)?;
        let existing = directory.join("ipc.token");
        if existing.try_exists()? {
            protect_user_path(&existing)?;
        }
        let path = directory.join("config.toml");
        let config = match fs::read_to_string(&path) {
            Ok(text) => toml::from_str(&text)?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let defaults = JarvisConfig::default();
                let text = toml::to_string_pretty(&defaults)?;
                match atomic_write(&path, text.as_bytes(), false) {
                    Ok(()) => defaults,
                    Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                        toml::from_str(&fs::read_to_string(&path)?)?
                    }
                    Err(error) => return Err(error.into()),
                }
            }
            Err(error) => return Err(error.into()),
        };
        Ok(Self {
            directory,
            current: Mutex::new(config),
        })
    }

    pub fn save(&self, config: &JarvisConfig) -> AppResult<()> {
        let serialized = toml::to_string_pretty(config)?;
        atomic_write(
            &self.directory.join("config.toml"),
            serialized.as_bytes(),
            true,
        )?;
        Ok(())
    }

    pub fn rotate_token(&self) -> AppResult<Token> {
        let encoded = hex(&random_bytes::<32>()?);
        atomic_write(&self.directory.join("ipc.token"), encoded.as_bytes(), true)?;
        Token::parse(&encoded)
    }

    pub fn token(&self) -> AppResult<Token> {
        let path = self.directory.join("ipc.token");
        match fs::read_to_string(&path) {
            Ok(token) => Token::parse(&token),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let encoded = hex(&random_bytes::<32>()?);
                match atomic_write(&path, encoded.as_bytes(), false) {
                    Ok(()) => Token::parse(&encoded),
                    Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                        Token::parse(&fs::read_to_string(&path)?)
                    }
                    Err(error) => Err(error.into()),
                }
            }
            Err(error) => Err(error.into()),
        }
    }
}

fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(DIGITS[usize::from(byte >> 4)] as char);
        out.push(DIGITS[usize::from(byte & 15)] as char);
    }
    out
}

pub struct Token([u8; 64]);

impl Token {
    fn parse(encoded: &str) -> AppResult<Self> {
        let encoded = encoded.trim().as_bytes();
        if !encoded.iter().all(u8::is_ascii_hexdigit) || encoded.len() != 64 {
            return Err("ipc.token must contain exactly 64 hexadecimal digits".into());
        }
        Ok(Self(encoded.try_into()?))
    }

    pub fn matches(&self, supplied: &str) -> bool {
        let Ok(bytes) = <&[u8; 64]>::try_from(supplied.as_bytes()) else {
            return false;
        };
        let mut difference = 0u8;
        for (&expected, &actual) in self.0.iter().zip(bytes.iter()) {
            // Prevent the optimizer from replacing this fixed-length comparison
            // with an equality routine that returns at the first differing byte.
            difference |= std::hint::black_box(expected ^ actual);
        }
        difference == 0
    }
}

fn atomic_write(path: &Path, data: &[u8], replace: bool) -> io::Result<()> {
    let suffix = hex(&random_bytes::<16>().map_err(io::Error::other)?);
    let tmp = path.with_extension(format!("{suffix}.tmp"));
    let mut file = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
    // Protect the staging file before writing any secret or publishing the name.
    let result = protect_user_path(&tmp)
        .map_err(io::Error::other)
        .and_then(|()| file.write_all(data))
        .and_then(|()| file.sync_all());
    drop(file);
    let result = result.and_then(|()| atomic_rename(&tmp, path, replace));
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}

// The self-test never uses the operator's live config or IPC token.
pub struct TestDirectory(pub PathBuf);

impl TestDirectory {
    pub fn new() -> AppResult<Self> {
        let path = env::temp_dir().join(format!(
            "jarvis-selftest-{}-{}",
            std::process::id(),
            hex(&random_bytes::<8>()?)
        ));
        fs::create_dir(&path)?;
        Ok(Self(path))
    }
}

impl Drop for TestDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jarvis_protocol::ThemeGrade;

    #[test]
    fn config_is_atomically_replaced_and_token_is_reused() {
        let dir = TestDirectory::new().unwrap();
        let store = ConfigStore::load(dir.0.clone()).unwrap();
        let token = store.token().unwrap();
        let file_contents = fs::read_to_string(dir.0.join("ipc.token")).unwrap();
        assert!(token.matches(&file_contents));
        assert!(!token.matches(&file_contents[..63]));
        let bad = format!(
            "{}{}",
            if file_contents.starts_with('a') {
                'b'
            } else {
                'a'
            },
            &file_contents[1..]
        );
        assert!(!token.matches(&bad));

        let changed = JarvisConfig {
            theme: ThemeGrade::Paper,
            ..JarvisConfig::default()
        };
        store.save(&changed).unwrap();
        let reloaded = ConfigStore::load(dir.0.clone()).unwrap();
        assert_eq!(*reloaded.current.lock().unwrap(), changed);
        assert!(reloaded.token().unwrap().matches(&file_contents));
        assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 2);
    }

    #[test]
    fn rotation_invalidates_previous_token_and_publishes_new_value() {
        let dir = TestDirectory::new().unwrap();
        let store = ConfigStore::load(dir.0.clone()).unwrap();
        let previous = store.rotate_token().unwrap();
        let current = store.rotate_token().unwrap();
        let published = fs::read_to_string(dir.0.join("ipc.token")).unwrap();
        assert!(!previous.matches(&published));
        assert!(current.matches(&published));
        assert_eq!(published.len(), 64);
        assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 2);
    }

    #[test]
    fn competing_token_initializations_use_the_token_that_was_published() {
        let dir = TestDirectory::new().unwrap();
        let store = ConfigStore::load(dir.0.clone()).unwrap();
        let tokens = std::thread::scope(|scope| {
            let readers: Vec<_> = (0..8)
                .map(|_| scope.spawn(|| store.token().unwrap()))
                .collect();
            readers
                .into_iter()
                .map(|reader| reader.join().unwrap())
                .collect::<Vec<_>>()
        });
        let on_disk = fs::read_to_string(dir.0.join("ipc.token")).unwrap();
        assert!(tokens.iter().all(|token| token.matches(&on_disk)));
    }

    #[test]
    fn corrupt_config_cannot_be_overwritten_by_startup() {
        let dir = TestDirectory::new().unwrap();
        let config = dir.0.join("config.toml");
        fs::write(&config, "not toml *****").unwrap();
        assert!(ConfigStore::load(dir.0.clone()).is_err());
        assert_eq!(fs::read_to_string(config).unwrap(), "not toml *****");
    }
}
