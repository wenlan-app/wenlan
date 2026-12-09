// SPDX-License-Identifier: Apache-2.0
//! Detect credential literals before rules or skill assets leave their tool.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

use anyhow::Result;
use base64::{engine::general_purpose::STANDARD_NO_PAD, Engine as _};
use regex::Regex;
use sha2::{Digest as _, Sha256};

static EXPLICIT_CREDENTIAL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"\b(?:sk-[A-Za-z0-9_-]{20,}|gh[pousr]_[A-Za-z0-9]{20,}",
        r"|github_pat_[A-Za-z0-9_]{20,}|xox[baprs]-[A-Za-z0-9-]{16,}",
        r"|(?:AKIA|ASIA)[A-Z0-9]{16}|AIza[A-Za-z0-9_-]{35}|wlt_[a-f0-9]{64})\b",
        r"|\beyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{16,}\b",
        r"|(?i:\bbearer[ \t]+[A-Za-z0-9_.~+/-]{20,})",
        r#"|(?i:\b(?:proxy[-_])?authorization["']?[ \t]*[:=][ \t]*["']?(?:basic|bearer)[ \t]+[A-Za-z0-9][A-Za-z0-9_.~+/-]*)"#,
        r#"|(?i:\b[a-z][a-z0-9+.-]*://[^:/@?#\s"'\x60]+:[^/@?#\s"'\x60]+@)"#,
        r#"|(?i:[?&](?:token|api[_-]?key|secret|password)=(?:[a-z0-9]|%[a-f0-9]{2})[^\s"'#&\x60]*)"#,
        // Webhook URLs whose secret is the path itself.
        r"|(?i:\bhooks\.slack\.com/services/T[A-Z0-9]+/B[A-Z0-9]+/[A-Z0-9]{16,})",
        r"|(?i:\bdiscord(?:app)?\.com/api/webhooks/[0-9]+/[A-Z0-9_-]{20,})",
    ))
    .expect("explicit credential pattern")
});

static BASIC: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\bbasic[ \t]+([a-z0-9+/]+={0,2})").expect("Basic credential pattern")
});

static BARE_USERINFO: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b[A-Za-z0-9_.%+-]+:([A-Za-z0-9%_.~+!-]+)@([A-Za-z0-9][A-Za-z0-9.-]*)")
        .expect("bare userinfo pattern")
});

static PACKAGE_VERSION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^v?[0-9]{1,4}(?:\.[0-9]+)*(?:[-+][A-Za-z0-9.+-]+)?$")
        .expect("package version pattern")
});

static ASSIGNMENT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r#"(?i)\b(?P<key>(?:[a-z0-9_]*[_-])?(?:api[_-]?key|secret|token|password|passwd|passphrase|access[_-]?key|[a-z0-9_]+[_-]pwd))\b["'\x60]?"#,
        r#"[ \t]*[:=][ \t]*(?:"(?P<double>(?:\\[^\r\n]|[^"\\\r\n])*)"|'(?P<single>(?:\\[^\r\n]|[^'\\\r\n])*)'|\x60(?P<tick>(?:\\[^\r\n]|[^\x60\\\r\n])*)\x60"#,
        r#"|(?P<bare><[^>\r\n]*>|\$\{[^}\r\n]*\}|\{env:[^}\r\n]*\}|[^\s"'\x60,;()\[\]}]+))"#,
    ))
    .expect("credential assignment pattern")
});

static ENV_REFERENCE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"^(?:\$(?:env:)?[A-Za-z_][A-Za-z0-9_]*",
        r"|\$\{(?:env:)?[A-Za-z_][A-Za-z0-9_]*\}|\{env:[A-Za-z_][A-Za-z0-9_]*\})$",
    ))
    .expect("environment reference pattern")
});

static PRIVATE_KEY_MARKER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"-----(BEGIN|END) ((?:[A-Z0-9]+ )*PRIVATE KEY)-----")
        .expect("private key boundary pattern")
});

fn assignment_literal(value: &str, quoted: bool, password_key: bool) -> bool {
    let value = value.trim();
    if ["password", "passwd", "passphrase", "changeme"]
        .iter()
        .any(|placeholder| value.eq_ignore_ascii_case(placeholder))
        || value.chars().count() < 8
        || ENV_REFERENCE.is_match(value)
        || value.starts_with('<') && value.ends_with('>')
        || value.get(..5).is_some_and(|prefix| {
            prefix.eq_ignore_ascii_case("your_")
                && value[5..]
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.'))
        })
        || value
            .bytes()
            .all(|byte| matches!(byte, b'x' | b'X' | b'*' | b'.'))
    {
        return false;
    }
    if value.bytes().all(|byte| byte.is_ascii_alphabetic()) {
        // Bare identifiers and quoted plain words occur in rule examples, but a
        // quoted word after a password key is how real passwords are written.
        return quoted && (password_key || value.bytes().any(|byte| byte.is_ascii_uppercase()));
    }
    quoted || !property_reference(value)
}

fn property_reference(value: &str) -> bool {
    if value.contains('.') || value.contains("::") {
        return value
            .split('.')
            .flat_map(|part| part.split("::"))
            .all(|part| {
                let mut bytes = part.bytes();
                bytes
                    .next()
                    .is_some_and(|byte| byte.is_ascii_alphabetic() || byte == b'_')
                    && bytes.all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
            });
    }
    value.contains('_')
        && value.starts_with(|ch: char| ch.is_ascii_alphabetic() || ch == '_')
        && value.split('_').all(|part| {
            part.trim_end_matches(|ch: char| ch.is_ascii_digit())
                .bytes()
                .all(|byte| byte.is_ascii_alphabetic())
        })
}

fn has_literal(line: &str) -> bool {
    EXPLICIT_CREDENTIAL.is_match(line)
        || BARE_USERINFO.captures_iter(line).any(|capture| {
            let host = capture[2].trim_end_matches('.');
            host.eq_ignore_ascii_case("localhost")
                || host.contains('.')
                || !PACKAGE_VERSION.is_match(&capture[1])
        })
        || BASIC.captures_iter(line).any(|capture| {
            STANDARD_NO_PAD
                .decode(capture[1].trim_end_matches('='))
                .is_ok_and(|bytes| bytes.contains(&b':'))
        })
        || ASSIGNMENT.captures_iter(line).any(|capture| {
            let key = capture.name("key").expect("assignment key").as_str();
            let quoted = ["double", "single", "tick"]
                .iter()
                .find_map(|name| capture.name(name));
            let value = quoted
                .or_else(|| capture.name("bare"))
                .expect("assignment value");
            let key = key.to_ascii_lowercase();
            let password_key = matches!(
                key.rsplit(['_', '-']).next(),
                Some("password" | "passwd" | "passphrase" | "pwd")
            );
            let tail = line[capture.get(0).expect("assignment").end()..].trim_start();
            (quoted.is_some() || !tail.starts_with(['(', '[', '.']))
                && assignment_literal(value.as_str(), quoted.is_some(), password_key)
        })
}

pub(crate) fn scanned_lines(text: &str) -> impl Iterator<Item = (usize, &str, bool)> {
    let lines = text.split_inclusive('\n').enumerate();
    let mut markers = lines
        .clone()
        .filter_map(|(index, line)| {
            let capture = PRIVATE_KEY_MARKER.captures(line)?;
            let kind = capture.get(1)?.as_str();
            let label = capture.get(2)?.as_str();
            Some((index, kind, label))
        })
        .peekable();
    lines.scan(false, move |in_key, (index, line)| {
        let marker = markers.next_if(|&(at, _, _)| at == index);
        let opening = marker.is_some_and(|(_, kind, _)| kind == "BEGIN");
        let has_key = *in_key || opening || has_literal(line);
        if let Some((_, _, label)) = marker {
            *in_key = opening
                && markers
                    .peek()
                    .is_some_and(|&(_, kind, closing)| kind == "END" && label == closing);
        }
        Some((index + 1, line, has_key))
    })
}

pub fn credential_line_numbers(text: &str) -> Vec<usize> {
    scanned_lines(text)
        .filter_map(|(number, _, has_key)| has_key.then_some(number))
        .collect()
}

/// Answers the scan already gave, for whole files. A setup's rule and skill
/// files are scanned again on every read of the setup, and the answer depends
/// on the text alone, so a text is scanned once. An entry is a salted SHA-256
/// of the text and the first line with a key, if any: a fixed, small size
/// whatever the text holds.
#[derive(Default)]
struct Scanned {
    recent: HashMap<[u8; 32], Option<usize>>,
    /// The entries from before `recent` filled up. One that is asked for
    /// again moves back to `recent`, so a setup with more texts than one map
    /// holds still finds most of them.
    older: HashMap<[u8; 32], Option<usize>>,
}

impl Scanned {
    /// Texts in one map before it becomes the older one.
    const MOST: usize = 8192;

    fn get(&mut self, key: &[u8; 32]) -> Option<Option<usize>> {
        if let Some(line) = self.recent.get(key) {
            return Some(*line);
        }
        let line = self.older.remove(key)?;
        self.put(*key, line);
        Some(line)
    }

    fn put(&mut self, key: [u8; 32], line: Option<usize>) {
        if self.recent.len() >= Self::MOST {
            self.older = std::mem::take(&mut self.recent);
        }
        self.recent.insert(key, line);
    }
}

static SCANNED: LazyLock<Mutex<Scanned>> = LazyLock::new(Mutex::default);
/// Different on every run, so a stored hash cannot be matched against a guess
/// of the text.
static SALT: LazyLock<[u8; 16]> = LazyLock::new(|| {
    use std::hash::{BuildHasher as _, Hasher as _};
    let part = || {
        std::collections::hash_map::RandomState::new()
            .build_hasher()
            .finish()
            .to_le_bytes()
    };
    let mut salt = [0; 16];
    salt[..8].copy_from_slice(&part());
    salt[8..].copy_from_slice(&part());
    salt
});
/// A shorter text is scanned about as fast as it is hashed, and single lines
/// checked one by one would only fill the memory.
const LEAST_REMEMBERED_BYTES: usize = 4096;

fn first_credential_line(text: &str) -> Option<usize> {
    let scan = || {
        scanned_lines(text)
            .find(|(_, _, has_key)| *has_key)
            .map(|(number, _, _)| number)
    };
    if text.len() < LEAST_REMEMBERED_BYTES {
        return scan();
    }
    let key: [u8; 32] = Sha256::new()
        .chain_update(*SALT)
        .chain_update(text.as_bytes())
        .finalize()
        .into();
    let scanned = || {
        SCANNED
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    };
    if let Some(line) = scanned().get(&key) {
        return line;
    }
    let line = scan();
    scanned().put(key, line);
    line
}

/// Error messages identify only the position of the suspected credential.
pub fn reject_secret_lines(text: &str) -> Result<()> {
    if let Some(number) = first_credential_line(text) {
        anyhow::bail!("possible credential on line {number}");
    }
    Ok(())
}

pub fn contains_credential_bytes(bytes: &[u8]) -> bool {
    reject_secret_lines(&String::from_utf8_lossy(bytes)).is_err()
}

pub const CREDENTIAL_FILE_REASON: &str =
    "Holds text that looks like a key, so Wenlan leaves it where it is.";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rulesync_credential_scan_marks_literals_and_complete_private_key_blocks() {
        let text = concat!(
            "ordinary rule\r\n",
            "Authorization: Basic Zml4dHVyZTpydWxlLW9ubHk=\r\n",
            "const headers = { Authorization: 'Bearer zn7SpKc2bVT9jpD4RfyK2Hwg4zfcQFtQ29xwBwC2enAZpx3sY5hcpTMcqdX' };\r\n",
            "Use https://example:rule-credential-fixture@fixture.invalid\r\n",
            "Use example:rule-credential-fixture@localhost\r\n",
            "Use example:rule-credential-fixture@internal-host\r\n",
            "Use https://fixture.invalid/?token=rule-query-fixture\r\n",
            "api-key: w79wxza928af410e9c4f36xdpycb01h6\r\n",
            "SERVICE_TOKEN=Z8sm1sFz7dJ5dKwS9E4nyP2g_87\r\n",
            "api-key: \x60w79wxza928af410e9c4f36xdpycb01h6\x60\r\n",
            "-----BEGIN OPENSSH PRIVATE KEY-----\r\n",
            "fixture-only-payload\r\n",
            "-----END OPENSSH PRIVATE KEY-----\r\n",
            "ordinary rule again",
        );
        assert_eq!(credential_line_numbers(text), (2..=13).collect::<Vec<_>>());
        assert_eq!(
            reject_secret_lines(text).unwrap_err().to_string(),
            "possible credential on line 2"
        );
    }

    /// A webhook URL whose secret is its path, written in ordinary prose.
    #[test]
    fn rulesync_credential_scan_marks_a_webhook_url_with_its_secret_in_the_path() {
        let text = concat!(
            "Post deploy notes to https://hooks.slack.com/services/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t when done.\n",
            "Alerts go to https://discord.com/api/webhooks/123456789012345678/fixture-only-not-a-real-webhook-token\n",
            "Post to the team's https://hooks.slack.com/services/... webhook.\n",
            "Read https://discord.com/developers/docs/resources/webhook first.\n",
        );
        assert_eq!(credential_line_numbers(text), [1, 2]);
    }

    #[test]
    fn rulesync_credential_scan_refuses_short_and_low_entropy_assignments() {
        let fixtures = [
            "DB_PASSWORD=Summer2024!",
            "password: correct-horse-battery-staple",
            "token: 3f9a2b7c1d8e4f60",
            "PASSWORD=synthetic-rule-credential",
            "- DB_PASSWORD = \"Summer2024!\".",
            "DB_PASSWORD=Summer2024.",
            r#"PASSWORD="Pass\"word42!""#,
            "TOKEN=${TOKEN:-fallback-password}",
            "password: \"sunshinemeadow\"",
            "DB_PASSWORD='correcthorsebattery'",
            "passphrase = \"lowercaseonlywords\"",
            "db_pwd: \"meadowlarksong\"",
        ];
        assert_eq!(
            credential_line_numbers(&fixtures.join("\n")),
            (1..=fixtures.len()).collect::<Vec<_>>()
        );
    }

    #[test]
    fn rulesync_credential_scan_ignores_identifiers_calls_env_lookups_and_plain_words() {
        let text = concat!(
            "token = data.get(\"token\")\n",
            "token = response.json()[\"token\"]\n",
            "api_key = os.getenv(\"KEY\")\n",
            "api_key = os.environ[\"X\"]\n",
            "token = current_token_from_storage_v2026\n",
            "token = library.api_v2.current_token_2026\n",
            "token = getTokenFromDatabase2026(user)\n",
            "token = authorization\n",
            "secret: 'uncharacteristicallylongword'\n",
            "token = env::var(\"TOKEN\")\n",
            "api_key = process.env.OPENAI2KEY\n",
            "password = $DATABASE_PASSWORD\n",
            "password = '${DATABASE_PASSWORD}'\n",
            "access_key: <insert key here>\n",
            "token = \"YOUR_TOKEN_HERE\"\n",
            "password = 'xxxxxxxx'\n",
            "token = '********'\n",
            "api_key: '........'\n",
            "Authorization: Bearer ${AUTH_TOKEN}\n",
            "https://fixture.invalid/?token=$TOKEN\n",
            "password = userpassword\n",
            "password: 'password'\n",
            "password = \"changeme\"\n",
            "PWD=/home/example\n",
            "pwd = \"somewhere\"\n",
        );
        assert!(credential_line_numbers(text).is_empty());
    }

    #[test]
    fn rulesync_credential_scan_of_a_file_is_remembered_and_gives_the_same_answer() {
        let filler = "An ordinary rule line.\n".repeat(400);
        let clean = format!("{filler}the end");
        let keyed = format!("{filler}SERVICE_TOKEN=Z8sm1sFz7dJ5dKwS9E4nyP2g_87\n{filler}");
        for _ in 0..2 {
            assert!(reject_secret_lines(&clean).is_ok());
            assert_eq!(
                reject_secret_lines(&keyed).unwrap_err().to_string(),
                "possible credential on line 401"
            );
            assert!(contains_credential_bytes(keyed.as_bytes()));
            assert_eq!(credential_line_numbers(&keyed), [401]);
        }

        // A full map becomes the older one; an entry asked for again is kept.
        let key = |n: usize| {
            let mut key = [0; 32];
            key[..8].copy_from_slice(&n.to_le_bytes());
            key
        };
        let mut scanned = Scanned::default();
        scanned.put(key(0), Some(7));
        for n in 1..=Scanned::MOST {
            scanned.put(key(n), None);
        }
        assert_eq!(scanned.recent.len(), 1);
        assert_eq!(scanned.get(&key(0)), Some(Some(7)));
        assert_eq!(scanned.get(&key(1)), Some(None));
        assert_eq!(scanned.recent.len(), 3);
        for n in Scanned::MOST + 1..=2 * Scanned::MOST {
            scanned.put(key(n), None);
        }
        assert_eq!(scanned.get(&key(0)), Some(Some(7)));
        assert_eq!(scanned.get(&key(2)), None);
        assert!(scanned.recent.len() + scanned.older.len() <= 2 * Scanned::MOST);
    }
}
