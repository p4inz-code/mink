//! The support report: what to paste into a report when setup misbehaves.
//!
//! It holds the setup version, the Windows version, what the Doctor found and the last lines of the setup log.
//! Nothing is sent anywhere. The person reads it first, then chooses to copy it or to open a prefilled GitHub
//! issue. Before it is shown, the user name, the computer name and the profile folder are replaced, so it is
//! safe to paste into a public issue.

use super::doctor::Check;

/// The email address shown next to the issue button.
pub const SUPPORT_EMAIL: &str = "atharva.patil.cg@gmail.com";

/// What identifies this person's account on this PC.
#[derive(Debug, Clone, Default)]
pub struct Identity {
    /// `%USERPROFILE%`, such as `C:\Users\Ana`.
    pub profile: String,
    /// The user name, such as `Ana`.
    pub user: String,
    /// The computer name.
    pub computer: String,
}

impl Identity {
    /// Reads the identity of the running account.
    pub fn current() -> Self {
        let get = |name: &str| std::env::var(name).unwrap_or_default();
        Self { profile: get("USERPROFILE"), user: get("USERNAME"), computer: get("COMPUTERNAME") }
    }
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Replaces every case-insensitive occurrence of `needle` that is not part of a longer word.
fn replace_word(text: &str, needle: &str, with: &str) -> String {
    if needle.chars().count() < 2 {
        return text.to_string();
    }
    let lower_text: Vec<char> = text.chars().flat_map(|c| c.to_lowercase()).collect();
    let chars: Vec<char> = text.chars().collect();
    // Lowercasing can change the length for a few letters; fall back to a plain pass in that case.
    if lower_text.len() != chars.len() {
        return text.replace(needle, with);
    }
    let want: Vec<char> = needle.chars().flat_map(|c| c.to_lowercase()).collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        let end = i + want.len();
        if end <= chars.len()
            && lower_text[i..end] == want[..]
            && (i == 0 || !is_word_char(chars[i - 1]))
            && (end == chars.len() || !is_word_char(chars[end]))
        {
            out.push_str(with);
            i = end;
        } else {
            out.push(chars[i]);
            i += 1;
        }
    }
    out
}

/// Replaces the profile folder, the user name and the computer name.
pub fn redact(text: &str, who: &Identity) -> String {
    let mut out = text.to_string();
    if !who.profile.is_empty() {
        let back = who.profile.trim_end_matches(['\\', '/']).to_string();
        let forward = back.replace('\\', "/");
        let double = back.replace('\\', "\\\\");
        for variant in [double, back, forward] {
            out = replace_prefix_ci(&out, &variant, "%USERPROFILE%");
        }
    }
    if !who.user.is_empty() {
        out = replace_word(&out, &who.user, "<user>");
    }
    if !who.computer.is_empty() {
        out = replace_word(&out, &who.computer, "<computer>");
    }
    out
}

fn replace_prefix_ci(text: &str, needle: &str, with: &str) -> String {
    let lower_text = text.to_lowercase();
    let lower_needle = needle.to_lowercase();
    if lower_text.len() != text.len() || lower_needle.len() != needle.len() {
        return text.replace(needle, with);
    }
    let mut out = String::new();
    let mut from = 0;
    while let Some(at) = lower_text[from..].find(&lower_needle) {
        let start = from + at;
        out.push_str(&text[from..start]);
        out.push_str(with);
        from = start + needle.len();
    }
    out.push_str(&text[from..]);
    out
}

/// What goes into the report besides the Doctor.
pub struct Facts<'a> {
    /// The setup version.
    pub version: &'a str,
    /// `install` or `uninstall`.
    pub task: &'a str,
    /// The Windows version text, if it could be read.
    pub windows: Option<String>,
    /// The install folder, if any.
    pub folder: Option<String>,
    /// The last log lines of the running or finished job.
    pub log: Vec<String>,
    /// The last error, if the job failed.
    pub error: Option<String>,
}

/// Builds the report text and redacts it.
pub fn build(facts: &Facts, checks: &[Check], who: &Identity) -> String {
    let mut text = String::new();
    text.push_str(&format!("MINK Setup {} ({})\n", facts.version, facts.task));
    text.push_str(&format!("Windows: {}\n", facts.windows.clone().unwrap_or_else(|| "unknown".to_string())));
    text.push_str(&format!("Install folder: {}\n", facts.folder.clone().unwrap_or_else(|| "none yet".to_string())));
    if let Some(error) = &facts.error {
        text.push_str(&format!("Error: {error}\n"));
    }
    if !checks.is_empty() {
        text.push_str("\nDoctor:\n");
        for c in checks {
            text.push_str(&format!("- [{}] {}: {}\n", c.state.word(), c.title, c.detail));
        }
    }
    if !facts.log.is_empty() {
        text.push_str("\nSetup log (last lines):\n");
        let skip = facts.log.len().saturating_sub(20);
        for line in &facts.log[skip..] {
            text.push_str(&format!("  {line}\n"));
        }
    }
    redact(&text, who)
}
