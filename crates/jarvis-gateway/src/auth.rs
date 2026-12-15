use crate::{Error, Result};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
    time::Instant,
};
#[cfg(windows)]
use windows_sys::Win32::Security::Cryptography::{
    BCryptGenRandom, BCRYPT_USE_SYSTEM_PREFERRED_RNG,
};

fn hex(data: &[u8]) -> String {
    const DIGITS: &[u8] = b"0123456789abcdef";
    data.iter()
        .flat_map(|x| {
            [
                DIGITS[(x >> 4) as usize] as char,
                DIGITS[(x & 15) as usize] as char,
            ]
        })
        .collect()
}

// FIPS 180-4 sections 5.1.1, 5.3.3 and 6.2. Operate on big-endian words modulo 2^32.
pub(crate) fn sha256(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut state: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let mut buf = data.to_vec();
    buf.push(128);
    while buf.len() % 64 != 56 {
        buf.push(0);
    }
    buf.extend_from_slice(&((data.len() as u64) * 8).to_be_bytes());
    for block in buf.as_chunks::<64>().0 {
        let mut w = [0u32; 64];
        for (i, word) in block.as_chunks::<4>().0.iter().enumerate() {
            w[i] = u32::from_be_bytes(*word);
        }
        for i in 16..64 {
            let x = w[i - 15];
            let y = w[i - 2];
            let s0 = x.rotate_right(7) ^ x.rotate_right(18) ^ (x >> 3);
            let s1 = y.rotate_right(17) ^ y.rotate_right(19) ^ (y >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = state;
        for i in 0..64 {
            let t1 = h
                .wrapping_add(e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25))
                .wrapping_add((e & f) ^ (!e & g))
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let t2 = (a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22))
                .wrapping_add((a & b) ^ (a & c) ^ (b & c));
            [a, b, c, d, e, f, g, h] = [t1.wrapping_add(t2), a, b, c, d.wrapping_add(t1), e, f, g];
        }
        for (s, v) in state.iter_mut().zip([a, b, c, d, e, f, g, h]) {
            *s = s.wrapping_add(v);
        }
    }
    hex(&state.map(u32::to_be_bytes).concat())
}

pub(crate) fn equal(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && a.bytes()
            .zip(b.bytes())
            .fold(0u8, |d, (x, y)| d | std::hint::black_box(x ^ y))
            == 0
}

fn random(prefix: &str) -> Result<String> {
    let mut bytes = [0u8; 24];
    // The synchronous call fills exactly this live stack buffer using the system RNG.
    #[cfg(not(windows))]
    std::fs::File::open("/dev/urandom")
        .and_then(|mut f| std::io::Read::read_exact(&mut f, &mut bytes))
        .map_err(|_| Error::Internal)?;
    #[cfg(windows)]
    if unsafe {
        BCryptGenRandom(
            std::ptr::null_mut(),
            bytes.as_mut_ptr(),
            24,
            BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        )
    } != 0
    {
        return Err(Error::Internal);
    }
    Ok(format!("{prefix}{}", hex(&bytes)))
}
pub fn admin_key() -> Result<String> {
    random("jga_")
}
fn now() -> u64 {
    Utc::now().timestamp_millis() as u64
}
fn today() -> String {
    Utc::now().date_naive().to_string()
}

#[derive(Deserialize)]
pub struct Issue {
    pub label: String,
    pub daily_token_limit: u64,
    pub rpm_limit: u32,
    pub expires_in_hours: Option<u64>,
    pub allowed_models: Option<Vec<String>>,
}
#[derive(Serialize, Deserialize)]
struct Token {
    id: String,
    label: String,
    token_prefix: String,
    token_hash: String,
    created_at_ms: u64,
    expires_at_ms: Option<u64>,
    revoked: bool,
    daily_token_limit: u64,
    rpm_limit: u32,
    allowed_models: Vec<String>,
    usage_day: String,
    tokens_used_today: u64,
    requests_today: u64,
    blocked_today: u64,
}
impl Token {
    fn metadata(&self) -> Value {
        let mut v = json!(self);
        v.as_object_mut().unwrap().remove("token_hash");
        v
    }
    fn reset(&mut self, day: &str) {
        if self.usage_day != day {
            self.usage_day = day.into();
            self.tokens_used_today = 0;
            self.requests_today = 0;
            self.blocked_today = 0;
        }
    }
}
pub struct Store {
    dir: PathBuf,
    _lock: File,
    tokens: Vec<Token>,
    rpm: HashMap<usize, VecDeque<Instant>>,
    busy: HashSet<usize>,
    audit: VecDeque<Value>,
    failed: bool,
}
impl Store {
    pub fn open(dir: &Path) -> Result<Self> {
        fs::create_dir_all(dir)?;
        let lock = File::create(dir.join("gateway.lock"))?;
        lock.try_lock().map_err(|_| Error::Locked)?;
        let tokens = match fs::read(dir.join("tokens.json")) {
            Ok(data) => serde_json::from_slice(&data).map_err(|_| Error::Internal)?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => vec![],
            Err(e) => return Err(e.into()),
        };
        Ok(Self {
            dir: dir.into(),
            _lock: lock,
            tokens,
            rpm: HashMap::new(),
            busy: HashSet::new(),
            audit: VecDeque::new(),
            failed: false,
        })
    }
    fn save(&mut self) -> Result<()> {
        // Fail closed on a persistence error, including failed post-response billing.
        self.failed = true;
        let tmp = self.dir.join("tokens.json.tmp");
        let mut file = File::create(&tmp)?;
        file.write_all(&serde_json::to_vec(&self.tokens).map_err(|_| Error::Internal)?)?;
        file.sync_all()?;
        drop(file);
        fs::rename(tmp, self.dir.join("tokens.json"))?;
        self.failed = false;
        Ok(())
    }
    fn event(&mut self, i: usize, code: &str) {
        if self.audit.len() == 500 {
            self.audit.pop_front();
        }
        self.audit
            .push_back(json!({"at_ms":now(),"id":self.tokens[i].id,"code":code}));
    }
    pub(crate) fn audit(&self) -> Value {
        json!({"audit":self.audit})
    }
    pub fn issue(&mut self, req: Issue, models: &[String]) -> Result<Value> {
        let allowed = req.allowed_models.unwrap_or_else(|| models.to_vec());
        if req.label.trim().is_empty()
            || req.label.chars().count() > 128
            || req.label.contains("jgv_")
            || req.daily_token_limit == 0
            || req.rpm_limit == 0
            || allowed.is_empty()
            || allowed.iter().any(|m| !models.contains(m))
        {
            return Err(Error::Invalid);
        }
        let created = now();
        let expires = req
            .expires_in_hours
            .map(|h| {
                h.checked_mul(3600000)
                    .and_then(|v| v.checked_add(created))
                    .ok_or(Error::Invalid)
            })
            .transpose()?;
        let mut key = random("jgv_")?;
        while self.tokens.iter().any(|t| key.starts_with(&t.token_prefix)) {
            key = random("jgv_")?;
        }
        let token = Token {
            id: random("id_")?,
            label: req.label,
            token_prefix: key[..12].into(),
            token_hash: sha256(key.as_bytes()),
            created_at_ms: created,
            expires_at_ms: expires,
            revoked: false,
            daily_token_limit: req.daily_token_limit,
            rpm_limit: req.rpm_limit,
            allowed_models: allowed,
            usage_day: today(),
            tokens_used_today: 0,
            requests_today: 0,
            blocked_today: 0,
        };
        let mut out = token.metadata();
        out["token"] = json!(key);
        self.tokens.push(token);
        self.save()?;
        Ok(out)
    }
    pub(crate) fn list(&mut self) -> Value {
        let day = today();
        for t in &mut self.tokens {
            t.reset(&day);
        }
        json!({"tokens":self.tokens.iter().map(Token::metadata).collect::<Vec<_>>()})
    }
    pub(crate) fn revoke(&mut self, id: &str) -> Result<Value> {
        let i = self
            .tokens
            .iter()
            .position(|t| t.id == id || t.token_prefix == id)
            .ok_or(Error::Http(404, "TOKEN_NOT_FOUND"))?;
        self.tokens[i].revoked = true;
        self.save()?;
        self.event(i, "TOKEN_REVOKED");
        Ok(json!({"ok":true}))
    }
    // Records are append-only. Indices stay valid across the unlocked WinHTTP call.
    pub(crate) fn begin(
        &mut self,
        key: &str,
        payload: &Value,
        models: &[String],
    ) -> Result<(usize, Value)> {
        if self.failed {
            return Err(Error::Internal);
        }
        let hash = sha256(key.as_bytes());
        let i = self
            .tokens
            .iter()
            .position(|t| equal(&hash, &t.token_hash))
            .ok_or(Error::Http(401, "INVALID_TOKEN"))?;
        let t = &mut self.tokens[i];
        t.reset(&today());
        let queue = self.rpm.entry(i).or_default();
        let stamp = Instant::now();
        queue.retain(|ts| stamp.duration_since(*ts).as_secs() < 60);
        let result = if t.revoked {
            Err(Error::Http(401, "TOKEN_REVOKED"))
        } else if t.expires_at_ms.is_some_and(|v| now() >= v) {
            Err(Error::Http(401, "TOKEN_EXPIRED"))
        } else if t.tokens_used_today >= t.daily_token_limit {
            Err(Error::Http(429, "DAILY_QUOTA_EXCEEDED"))
        } else if queue.len() >= t.rpm_limit as usize || self.busy.contains(&i) {
            Err(Error::Http(429, "RATE_LIMITED"))
        } else {
            crate::policy::prepare(payload, models, &t.allowed_models)
        };
        match result {
            Ok(body) => {
                queue.push_back(stamp);
                self.busy.insert(i);
                t.requests_today += 1;
                Ok((i, body))
            }
            Err(e) => {
                t.blocked_today += 1;
                self.event(i, e.status().1);
                self.save()?;
                Err(e)
            }
        }
    }
    pub(crate) fn finish(&mut self, i: usize, cost: u64) -> Result<()> {
        self.busy.remove(&i);
        let t = &mut self.tokens[i];
        t.tokens_used_today = t.tokens_used_today.saturating_add(cost);
        self.event(
            i,
            if cost == 0 {
                "UPSTREAM_ERROR"
            } else {
                "FORWARDED"
            },
        );
        self.save()
    }
}
