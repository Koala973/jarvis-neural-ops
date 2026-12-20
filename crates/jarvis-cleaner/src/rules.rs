use std::collections::{BTreeSet, HashSet};
use std::env;
use std::ffi::OsString;
use std::fs;
use std::path::{Component, Path, PathBuf};

use jarvis_protocol::CleanRiskLevel;
use serde::Deserialize;

use crate::safety::{self, PathIssue};
use crate::CleanerError;

const RULES_PATH: &str = "rules/cleaner/default_rules.toml";
pub(crate) const EMBEDDED_RULES: &str = include_str!("../../../rules/cleaner/default_rules.toml");

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RuleSet {
    rules: Vec<Rule>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Rule {
    pub id: String,
    pub name: String,
    pub group: String,
    pub description: String,
    pub risk: CleanRiskLevel,
    pub default_selected: bool,
    #[serde(default)]
    pub min_age_secs: u64,
    #[serde(default)]
    pub files_only: bool,
    paths: Vec<String>,
}

#[derive(Default)]
pub(crate) struct ResolvedRoots {
    pub paths: Vec<PathBuf>,
    pub reparse: BTreeSet<PathBuf>,
    pub errors: Vec<(PathBuf, CleanerError)>,
}

impl ResolvedRoots {
    pub(crate) fn record(&mut self, path: &Path, issue: PathIssue) {
        match issue {
            PathIssue::Reparse(point) => {
                self.reparse.insert(point);
            }
            PathIssue::Error(CleanerError::Io(error))
                if error.kind() == std::io::ErrorKind::NotFound => {}
            PathIssue::Error(error) => self.errors.push((path.to_path_buf(), error)),
        }
    }
}

pub(crate) fn parse(raw: &str) -> Result<Vec<Rule>, CleanerError> {
    let set: RuleSet =
        toml::from_str(raw).map_err(|error| CleanerError::RulesLoad(error.to_string()))?;
    let mut ids = HashSet::new();
    for rule in &set.rules {
        if rule.id.trim().is_empty() || !ids.insert(&rule.id) || rule.id == "extra_paths" {
            return Err(CleanerError::RulesLoad(format!(
                "invalid or duplicate rule id: {}",
                rule.id
            )));
        }
        if rule.paths.is_empty() || rule.paths.iter().any(|path| path.trim().is_empty()) {
            return Err(CleanerError::RulesLoad(format!(
                "missing path for rule {}",
                rule.id
            )));
        }
        if rule.risk == CleanRiskLevel::Caution && rule.default_selected {
            return Err(CleanerError::RulesLoad(format!(
                "caution rule {} cannot be preselected",
                rule.id
            )));
        }
    }
    Ok(set.rules)
}

pub(crate) fn load(path: &Path) -> Result<Vec<Rule>, CleanerError> {
    let raw = fs::read_to_string(path)
        .map_err(|error| CleanerError::RulesLoad(format!("{}: {error}", path.display())))?;
    parse(&raw).map_err(|error| CleanerError::RulesLoad(format!("{}: {error}", path.display())))
}

// Accept both a shipped copy of the full rules and sparse restrictions.
// Descriptive fields and paths are assertions only, never input to execution.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Overlay {
    rules: Vec<Restriction>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Restriction {
    id: String,
    enabled: Option<bool>,
    name: Option<String>,
    group: Option<String>,
    description: Option<String>,
    paths: Option<Vec<String>>,
    risk: Option<CleanRiskLevel>,
    default_selected: Option<bool>,
    min_age_secs: Option<u64>,
    files_only: Option<bool>,
}

fn risk_rank(risk: CleanRiskLevel) -> u8 {
    match risk {
        CleanRiskLevel::Safe => 0,
        CleanRiskLevel::Moderate => 1,
        CleanRiskLevel::Caution => 2,
    }
}

pub(crate) fn apply_overlay(
    executable: &Path,
    rules: &mut Vec<Rule>,
) -> Result<Option<PathBuf>, CleanerError> {
    let Some(base) = executable.parent().filter(|base| base.is_absolute()) else {
        return Err(CleanerError::RulesLoad("invalid executable path".into()));
    };
    let path = base.join(RULES_PATH);
    let raw = match fs::read_to_string(&path) {
        Ok(raw) => raw,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(CleanerError::RulesLoad(format!(
                "{}: {error}",
                path.display()
            )))
        }
    };
    let overlay: Overlay = toml::from_str(&raw)
        .map_err(|error| CleanerError::RulesLoad(format!("{}: {error}", path.display())))?;
    let mut seen = HashSet::new();
    let mut disabled = HashSet::new();
    for patch in overlay.rules {
        let invalid = || {
            CleanerError::RulesLoad(format!(
                "{}: invalid restriction for {}",
                path.display(),
                patch.id
            ))
        };
        let rule = rules
            .iter_mut()
            .find(|rule| rule.id == patch.id)
            .ok_or_else(invalid)?;
        let risk = patch.risk.unwrap_or(rule.risk);
        let selected = patch
            .default_selected
            .unwrap_or(rule.default_selected && risk != CleanRiskLevel::Caution);
        let age = patch.min_age_secs.unwrap_or(rule.min_age_secs);
        let files_only = patch.files_only.unwrap_or(rule.files_only);
        if !seen.insert(patch.id.clone())
            || patch.paths.is_some_and(|paths| paths != rule.paths)
            || patch.name.is_some_and(|name| name != rule.name)
            || patch.group.is_some_and(|group| group != rule.group)
            || patch
                .description
                .is_some_and(|description| description != rule.description)
            || risk_rank(risk) < risk_rank(rule.risk)
            || (selected && (!rule.default_selected || risk == CleanRiskLevel::Caution))
            || age < rule.min_age_secs
            || (rule.files_only && !files_only)
        {
            return Err(invalid());
        }
        rule.risk = risk;
        rule.default_selected = selected;
        rule.min_age_secs = age;
        rule.files_only = files_only;
        if patch.enabled == Some(false) {
            disabled.insert(patch.id);
        }
    }
    rules.retain(|rule| !disabled.contains(&rule.id));
    Ok(Some(path))
}

pub(crate) fn expand_env(pattern: &str, value: impl Fn(&str) -> Option<String>) -> Option<String> {
    let mut rest = pattern;
    let mut expanded = String::new();
    while let Some((prefix, variable_and_suffix)) = rest.split_once('%') {
        expanded.push_str(prefix);
        let (variable, suffix) = variable_and_suffix.split_once('%')?;
        let replacement = value(variable).filter(|value| !value.is_empty())?;
        expanded.push_str(&replacement);
        rest = suffix;
    }
    expanded.push_str(rest);
    Some(expanded)
}

impl Rule {
    pub(crate) fn resolve(&self) -> ResolvedRoots {
        let mut roots = ResolvedRoots::default();
        for pattern in &self.paths {
            if let Some(expanded) = expand_env(pattern, |variable| env::var(variable).ok()) {
                let path = Path::new(&expanded);
                let mut prefix = PathBuf::new();
                let mut remaining = Vec::new();
                for component in path.components() {
                    if !remaining.is_empty()
                        || (matches!(component, Component::Normal(_))
                            && has_wildcard(component.as_os_str()))
                    {
                        remaining.push(component);
                    } else {
                        prefix.push(component);
                    }
                }
                resolve_pattern(&prefix, &remaining, self.files_only, &mut roots);
            }
        }
        roots
            .paths
            .sort_by_cached_key(|path| safety::path_key(path));
        roots
            .paths
            .dedup_by(|right, left| safety::path_key(right) == safety::path_key(left));
        roots
    }
}

fn has_wildcard(component: &std::ffi::OsStr) -> bool {
    component.to_string_lossy().contains(['*', '?'])
}

fn resolve_pattern(
    prefix: &Path,
    remaining: &[Component<'_>],
    files_only: bool,
    roots: &mut ResolvedRoots,
) {
    let inspected = match safety::inspect(prefix) {
        Ok(inspected) => inspected,
        Err(issue) => {
            roots.record(prefix, issue);
            return;
        }
    };
    let Some((pattern, rest)) = remaining.split_first() else {
        match safety::validate_safe_target(&inspected.path) {
            Ok(()) if !files_only || inspected.metadata.is_file() => {
                roots.paths.push(inspected.path.clone())
            }
            Ok(()) => {}
            Err(error) => roots.record(prefix, error.into()),
        }
        return;
    };

    let Component::Normal(pattern) = pattern else {
        roots.record(
            prefix,
            CleanerError::BlockedPath(prefix.display().to_string()).into(),
        );
        return;
    };
    if !inspected.metadata.is_dir() {
        return;
    }
    let path = &inspected.path;
    if !has_wildcard(pattern) {
        resolve_pattern(&path.join(pattern), rest, files_only, roots);
        return;
    }

    let entries = match fs::read_dir(path) {
        Ok(entries) => entries,
        Err(error) => {
            roots.record(path, error.into());
            return;
        }
    };
    for entry in entries {
        match entry {
            Ok(entry)
                if wildcard_matches(pattern.to_string_lossy().as_ref(), entry.file_name()) =>
            {
                resolve_pattern(&entry.path(), rest, files_only, roots);
            }
            Ok(_) => {}
            Err(error) => roots.record(path, error.into()),
        }
    }
}

fn wildcard_matches(pattern: &str, name: OsString) -> bool {
    #[cfg(windows)]
    let (pattern, name) = (
        pattern.to_lowercase(),
        name.to_string_lossy().to_lowercase(),
    );
    #[cfg(not(windows))]
    let name = name.to_string_lossy();

    let pattern: Vec<char> = pattern.chars().collect();
    let name: Vec<char> = name.chars().collect();
    let (mut p, mut n) = (0, 0);
    let mut star = None;
    while n < name.len() {
        match pattern.get(p) {
            Some('*') => {
                star = Some((p, n));
                p += 1;
            }
            Some(&ch) if ch == '?' || ch == name[n] => {
                p += 1;
                n += 1;
            }
            _ => match star {
                Some((previous_star, consumed)) => {
                    n = consumed + 1;
                    p = previous_star + 1;
                    star = Some((previous_star, n));
                }
                None => return false,
            },
        }
    }
    pattern[p..].iter().all(|&ch| ch == '*')
}
