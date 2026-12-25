//! Mandatory bounded telemetry protection; extra keys only extend the baseline.
use regex::{Captures, Regex, Replacer};
use serde_json::{Map, Value};
use std::{borrow::Cow, collections::HashSet, sync::LazyLock};

pub const REDACTED: &str = "[REDACTED]";
const MAX_BYTES: usize = 256 * 1024;
const FIELDS: &[&str] = &[
    "password",
    "secret",
    "token",
    "api_key",
    "apikey",
    "access_token",
    "refresh_token",
    "private_key",
    "reference_key",
    "passwd",
    "passphrase",
    "pwd",
    "credential",
    "credentials",
    "basic_auth",
    "jwt",
    "csrf",
    "xsrf",
    "signing_key",
    "encryption_key",
    "master_key",
    "ssh_key",
    "pem",
    "keystore",
    "keychain",
    "recovery_code",
    "backup_code",
    "card_number",
    "cvv",
    "cvc",
    "pin",
    "expiry",
    "phone",
    "telephone",
    "bearer",
    "session_id",
    "otp",
    "verification_code",
    "iban",
    "routing_number",
    "account_number",
    "bank_account",
    "passport",
    "drivers_license",
    "connection_string",
    "database_url",
    "dsn",
    "redis_url",
    "mongo_uri",
    "authorization",
    "cookie",
    "ssn",
    "credit_card",
    "client_secret",
    "x_api_key",
    "accessToken",
    "refreshToken",
    "privateKey",
    "referenceKey",
    "clientSecret",
    "_debug_probe",
];

struct Patterns {
    header: Regex,
    bearer: Regex,
    tokens: Regex,
    ssn: Regex,
    pem: Regex,
    pem_start: Regex,
    url: Regex,
    slack_webhook_path: Regex,
    discord_webhook_path: Regex,
    card: Regex,
    malformed: Regex,
    percent_assignment: Regex,
    generic_assignment: Regex,
    acronym_camel: Regex,
    camel: Regex,
    separators: Regex,
    value: Regex,
}
static PATTERNS: LazyLock<Option<Patterns>> = LazyLock::new(|| {
    Some(Patterns {
        header: Regex::new(r"(?i)\b(Authorization|Proxy-Authorization|Cookie|Set-Cookie)\s*:\s*[^\r\n]*").ok()?,
        bearer: Regex::new(r"(?i)\b(Bearer|Basic)\s+[A-Za-z0-9._~+/-]{4,}={0,2}").ok()?,
        tokens: Regex::new(concat!(
            r"\bdbundle_(?:proj|mem|sec|probe|agent|invite|org_invite|org_transfer|whsec|asec)_[A-Za-z0-9_-]+\b",
            r"|\beyJ[A-Za-z0-9_-]{10,}\.eyJ[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}\b",
            r"|\b(?:AKIA|ASIA)[0-9A-Z]{16}\b",
            r"|\b(?:(?:sk|rk)_(?:live|test)_[0-9A-Za-z]{16,}|whsec_[0-9A-Za-z]{16,})\b",
            r"|\b(?:gh[pousr]_[A-Za-z0-9]{36,}|github_pat_[A-Za-z0-9_]{22,})\b",
            r"|\bsk-(?:proj-|ant-)[A-Za-z0-9_-]{20,}\b",
            r"|\bAIza[0-9A-Za-z_-]{35}\b",
            r"|\bxox[bpears]-[0-9A-Za-z-]{10,}\b",
            r"|\bSG\.[A-Za-z0-9_-]{22}\.[A-Za-z0-9_-]{43}\b",
            r"|\bsbp_[a-f0-9]{40}\b",
            r"|\bre_[A-Za-z0-9_]{20,}\b",
            r"|\b(?:npm_[A-Za-z0-9]{36}|pypi-[A-Za-z0-9_-]{20,})\b",
        ))
        .ok()?,
        ssn: Regex::new(r"\d{3}-\d{2}-\d{4}").ok()?,
        pem: Regex::new(r"(?i)-----BEGIN (?:RSA |EC |DSA |OPENSSH |ENCRYPTED |PGP )?PRIVATE KEY(?: BLOCK)?-----[\s\S]*?-----END (?:RSA |EC |DSA |OPENSSH |ENCRYPTED |PGP )?PRIVATE KEY(?: BLOCK)?-----").ok()?,
        pem_start: Regex::new(r"(?i)-----BEGIN (?:RSA |EC |DSA |OPENSSH |ENCRYPTED |PGP )?PRIVATE KEY(?: BLOCK)?-----").ok()?,
        url: Regex::new(r#"(?i)\b(?:https?|postgres(?:ql)?|mysql|mariadb|mongodb(?:\+srv)?|rediss?|amqps?|s?ftp|wss?)://[^\s<>"']+"#).ok()?,
        slack_webhook_path: Regex::new(r"(?i)^/services/[^/]+").ok()?,
        discord_webhook_path: Regex::new(r"(?i)^(/api(?:/v\d+)?/webhooks/\d+/)[^/]+").ok()?,
        card: Regex::new(r"(?:[0-9][ -]?){12,18}[0-9]").ok()?,
        malformed: Regex::new(r#"(?i)(?:password|token|secret|authorization|cookie|api_key|apikey)["']?\s*[:=]"#).ok()?,
        percent_assignment: Regex::new(r"([A-Za-z0-9_.-]{1,128})%3([adAD])((?:%[0-9A-Fa-f]{2}|[^\s&,;])+)").ok()?,
        generic_assignment: Regex::new(r#"([A-Za-z0-9_.-]{1,128})(["']?\s*[:=]\s*)("(?:\\.|[^"])*"|'(?:\\.|[^'])*'|[^\s&,;]+)"#).ok()?,
        acronym_camel: Regex::new(r"([A-Z]+)([A-Z][a-z])").ok()?,
        camel: Regex::new(r"([a-z0-9])([A-Z])").ok()?,
        separators: Regex::new(r"[^a-z0-9]+").ok()?,
        value: Regex::new(r#"\A(?:"(?:\\.|[^"])*"|'(?:\\.|[^'])*'|[^\s&,;]+)"#).ok()?,
    })
});

#[derive(Clone)]
pub struct Privacy {
    fields: HashSet<String>,
    custom_broad_assignment: Option<Regex>,
    exact_fields: HashSet<String>,
    exact_assignment: Option<Regex>,
}

impl Privacy {
    pub fn new(additional: &[String]) -> Option<Self> {
        Self::with_exact_fields(additional, &[])
    }

    pub fn with_exact_fields(additional: &[String], exact: &[String]) -> Option<Self> {
        if additional.len().saturating_add(exact.len()) > 128
            || additional
                .iter()
                .chain(exact.iter())
                .any(|s| s.trim().is_empty() || s.len() > 64)
        {
            return None;
        }
        PATTERNS.as_ref()?;
        let fields = FIELDS
            .iter()
            .map(|s| canonical_key(s))
            .chain(additional.iter().map(|s| canonical_key(s)))
            .collect();
        let special_broad: Vec<_> = additional
            .iter()
            .filter(|s| !s.bytes().all(assignment_key_byte))
            .map(|s| regex::escape(s))
            .collect();
        let custom_broad_assignment = if special_broad.is_empty() {
            None
        } else {
            let names = special_broad.join("|");
            Some(
                Regex::new(&format!(
                    r#"(?i)({names})(["']?\s*[:=]\s*)(?:"(?:\\.|[^"])*"|'(?:\\.|[^'])*'|[^\s&,;]+)"#
                ))
                .ok()?,
            )
        };
        let mut exact_fields = HashSet::new();
        let mut exact_labels = Vec::new();
        for item in exact {
            let trimmed = item.trim();
            if exact_fields.insert(trimmed.to_ascii_lowercase()) {
                exact_labels.push(trimmed.to_owned());
            }
        }
        exact_labels.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
        let exact_assignment = if exact_labels.is_empty() {
            None
        } else {
            let exact_names = exact_labels
                .iter()
                .map(|s| regex::escape(s))
                .collect::<Vec<_>>()
                .join("|");
            Some(Regex::new(&format!(r#"(?i)({exact_names})(["']?\s*[:=]\s*)"#)).ok()?)
        };
        Some(Self {
            fields,
            custom_broad_assignment,
            exact_fields,
            exact_assignment,
        })
    }

    pub fn protect(&self, value: &Value) -> Option<Value> {
        let mut budget = Budget { nodes: 0, bytes: 0 };
        let output = self.visit(value, 0, true, &mut budget)?;
        (serde_json::to_vec(&output).ok()?.len() <= MAX_BYTES).then_some(output)
    }

    /// The protocol permits 500 probe items, while application containers remain
    /// limited to 256 entries. Optional diagnostics never consume primary data's
    /// budget or force an otherwise safe failure to be discarded.
    pub(crate) fn protect_payload(&self, value: &Value) -> Option<Value> {
        let Some(map) = value
            .as_object()
            .filter(|map| map.contains_key("probe_data"))
        else {
            return self.protect(value);
        };
        if map.len() > 256 {
            return None;
        }
        let mut budget = Budget { nodes: 1, bytes: 0 };
        let mut output = Map::new();
        for (key, nested) in map {
            if key == "probe_data" || key.len() > 128 {
                continue;
            }
            budget.charge(key.len())?;
            if self.scrub(key, true)?.as_ref() != key {
                continue;
            }
            let cleaned = if self.sensitive_key(key) {
                Value::String(REDACTED.into())
            } else {
                self.visit(nested, 1, true, &mut budget)?
            };
            output.insert(key.clone(), cleaned);
        }
        let probes = (|| {
            let probes = value["probe_data"].as_object()?;
            if probes.len() != 2 || probes.get("version")? != 1 {
                return None;
            }
            let items = probes.get("items")?.as_array()?;
            if items.is_empty() || items.len() > 500 {
                return None;
            }
            let mut optional = budget;
            optional.charge(32)?;
            let items = items
                .iter()
                .map(|item| self.visit(item, 3, true, &mut optional))
                .collect::<Option<Vec<_>>>()?;
            if items.iter().any(|item| !item["data"].is_object()) {
                return None;
            }
            Some(serde_json::json!({"version":1,"items":items}))
        })();
        if let Some(probes) = probes {
            output.insert("probe_data".into(), probes);
        }
        let output = Value::Object(output);
        (serde_json::to_vec(&output).ok()?.len() <= MAX_BYTES).then_some(output)
    }

    pub fn text(&self, text: &str) -> String {
        if text.len() > 16 * 1024 {
            return REDACTED.into();
        }
        self.scrub(text, true)
            .map(Cow::into_owned)
            .unwrap_or_else(|| REDACTED.into())
    }

    pub fn sensitive_key(&self, key: &str) -> bool {
        // Public helper calls receive the same bound as object/query traversal.
        // Never allocate or run the segment matcher for an unchecked long name.
        if key.len() > 128 {
            return true;
        }
        if self.exact_sensitive_key(key) {
            return true;
        }
        let trimmed = key.trim();
        if trimmed
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        {
            return self.fields.contains(trimmed);
        }
        let Some(p) = PATTERNS.as_ref() else {
            return true;
        };
        let acronym_split = p.acronym_camel.replace_all(trimmed, "${1}_${2}");
        let expanded = p
            .camel
            .replace_all(&acronym_split, "${1}_${2}")
            .to_lowercase();
        let parts: Vec<_> = p
            .separators
            .split(&expanded)
            .filter(|s| !s.is_empty())
            .collect();
        for start in 0..parts.len() {
            let mut joined = String::new();
            for part in &parts[start..] {
                joined.push_str(part);
                if self.fields.contains(&joined) {
                    return true;
                }
            }
        }
        false
    }

    fn exact_sensitive_key(&self, key: &str) -> bool {
        !self.exact_fields.is_empty()
            && self.exact_fields.contains(&key.trim().to_ascii_lowercase())
    }

    fn visit(
        &self,
        value: &Value,
        depth: usize,
        structured: bool,
        budget: &mut Budget,
    ) -> Option<Value> {
        budget.nodes += 1;
        if budget.nodes > 4096 {
            return None;
        }
        if depth > 16 {
            return Some(Value::String(REDACTED.into()));
        }
        match value {
            Value::String(s) => {
                if s.len() > 16 * 1024 {
                    return Some(Value::String(REDACTED.into()));
                }
                budget.charge(s.len())?;
                let trimmed = s.trim_start();
                if structured && (trimmed.starts_with('{') || trimmed.starts_with('[')) {
                    if let Ok(nested @ (Value::Object(_) | Value::Array(_))) =
                        serde_json::from_str::<Value>(trimmed)
                    {
                        let cleaned = self.visit(&nested, depth + 1, false, budget)?;
                        return Some(Value::String(serde_json::to_string(&cleaned).ok()?));
                    }
                }
                let output = self.scrub(s, true)?;
                if output.as_ref() == s
                    && (trimmed.starts_with('{') || trimmed.starts_with('['))
                    && PATTERNS.as_ref()?.malformed.is_match(trimmed)
                {
                    return Some(Value::String(REDACTED.into()));
                }
                Some(Value::String(output.into_owned()))
            }
            Value::Object(values) => {
                if values.len() > 256 {
                    return Some(Value::String(REDACTED.into()));
                }
                let mut output = Map::new();
                for (key, nested) in values {
                    if key.len() > 128 {
                        continue;
                    }
                    budget.charge(key.len())?;
                    if self.scrub(key, true)? != *key {
                        continue;
                    }
                    let cleaned = if self.sensitive_key(key) {
                        Value::String(REDACTED.into())
                    } else {
                        self.visit(nested, depth + 1, structured, budget)?
                    };
                    output.insert(key.clone(), cleaned);
                }
                Some(Value::Object(output))
            }
            Value::Array(values) => {
                if values.len() > 256 {
                    return Some(Value::String(REDACTED.into()));
                }
                values
                    .iter()
                    .map(|v| self.visit(v, depth + 1, structured, budget))
                    .collect::<Option<Vec<_>>>()
                    .map(Value::Array)
            }
            Value::Number(number) => {
                budget.charge(crate::wire::number_size(number)?)?;
                Some(value.clone())
            }
            _ => Some(value.clone()),
        }
    }

    fn scrub<'a>(&self, input: &'a str, scan_urls: bool) -> Option<Cow<'a, str>> {
        let p = PATTERNS.as_ref()?;
        if input.contains("-----") && p.pem_start.is_match(input) && !p.pem.is_match(input) {
            return Some(Cow::Borrowed(REDACTED));
        }
        // Targeted decoding of percent-encoded sensitive assignments without failing on
        // benign `%` sequences (for example `100% done`).
        let mut output = self.scrub_percent_assignments(input, &p.percent_assignment);
        // Scrub URLs and database/broker connection strings before generic assignments so
        // `scheme://user:secret@host` retains host/port context and `%5BREDACTED%5D` queries.
        if scan_urls && output.contains("://") {
            output = replace_cow(output, &p.url, |cap: &Captures<'_>| {
                let candidate = cap[0].trim_end_matches([')', '.', ',', ';']);
                let suffix = &cap[0][candidate.len()..];
                format!(
                    "{}{suffix}",
                    self.scrub_url(candidate, p)
                        .unwrap_or_else(|| REDACTED.into())
                )
            });
        }
        if output.contains("-----") {
            output = replace_cow(output, &p.pem, REDACTED);
        }
        if output.as_bytes().contains(&b':') {
            output = replace_cow(output, &p.header, "${1}: [REDACTED]");
        }
        if output.as_bytes().iter().any(|&b| b <= b' ' || b >= 0x80) {
            if let Cow::Owned(updated) = {
                let current: &str = &output;
                p.bearer.replace_all(current, |cap: &Captures<'_>| {
                    let (Some(found), Some(scheme)) = (cap.get(0), cap.get(1)) else {
                        return String::new();
                    };
                    let after = current[found.end()..].bytes().next();
                    if after.is_some_and(bearer_token_byte) {
                        found.as_str().to_owned()
                    } else {
                        format!("{} {REDACTED}", scheme.as_str())
                    }
                })
            } {
                output = Cow::Owned(updated);
            }
        }
        output = replace_cow(output, &p.tokens, REDACTED);
        if output.as_bytes().contains(&b'-') {
            if let Cow::Owned(updated) = {
                let current: &str = &output;
                p.ssn.replace_all(current, |cap: &Captures<'_>| {
                    let Some(found) = cap.get(0) else {
                        return String::new();
                    };
                    let before = current[..found.start()].bytes().next_back();
                    let after = current[found.end()..].bytes().next();
                    if before.is_some_and(identifier)
                        || after.is_some_and(identifier)
                        || !valid_ssn(found.as_str())
                    {
                        found.as_str().to_owned()
                    } else {
                        REDACTED.into()
                    }
                })
            } {
                output = Cow::Owned(updated);
            }
        }
        output = self.scrub_generic_assignments(output, &p.generic_assignment);
        if let Some(custom_broad) = self.custom_broad_assignment.as_ref() {
            if output.as_bytes().iter().any(|&b| b == b':' || b == b'=') {
                output = replace_cow(output, custom_broad, "${1}${2}[REDACTED]");
            }
        }
        output = self.scrub_exact_assignments(output, &p.value);
        if output.as_bytes().iter().any(u8::is_ascii_digit) {
            if let Cow::Owned(updated) = {
                let current: &str = &output;
                p.card.replace_all(current, |cap: &Captures<'_>| {
                    let Some(found) = cap.get(0) else {
                        return String::new();
                    };
                    let before = current[..found.start()].bytes().next_back();
                    let after = current[found.end()..].bytes().next();
                    if before.is_some_and(identifier)
                        || after.is_some_and(identifier)
                        || !valid_card(found.as_str())
                    {
                        found.as_str().to_owned()
                    } else {
                        REDACTED.into()
                    }
                })
            } {
                output = Cow::Owned(updated);
            }
        }
        Some(output)
    }

    fn scrub_percent_assignments<'a>(&self, input: &'a str, pattern: &Regex) -> Cow<'a, str> {
        if !input.as_bytes().contains(&b'%') {
            return Cow::Borrowed(input);
        }
        let mut output: Option<String> = None;
        let mut cursor = 0;
        let mut copied = 0;
        while let Some(cap) = pattern.captures_at(input, cursor) {
            let (Some(full), Some(lhs), Some(sep_hex)) = (cap.get(0), cap.get(1), cap.get(2))
            else {
                break;
            };
            let before = input[..full.start()].bytes().next_back();
            if !before.is_some_and(assignment_key_byte) && self.sensitive_key(lhs.as_str()) {
                let sep = if sep_hex.as_str().eq_ignore_ascii_case("a") {
                    ':'
                } else {
                    '='
                };
                let buf = output.get_or_insert_with(|| String::with_capacity(input.len()));
                buf.push_str(&input[copied..full.start()]);
                buf.push_str(lhs.as_str());
                buf.push(sep);
                buf.push_str(REDACTED);
                copied = full.end();
                cursor = full.end();
                continue;
            }
            cursor = sep_hex.end();
        }
        match output {
            Some(mut buf) => {
                buf.push_str(&input[copied..]);
                Cow::Owned(buf)
            }
            None => Cow::Borrowed(input),
        }
    }

    fn scrub_generic_assignments<'a>(&self, input: Cow<'a, str>, pattern: &Regex) -> Cow<'a, str> {
        if !input.as_bytes().iter().any(|&b| b == b':' || b == b'=') {
            return input;
        }
        let updated = {
            let src: &str = &input;
            let mut output: Option<String> = None;
            let mut cursor = 0;
            let mut copied = 0;
            while let Some(cap) = pattern.captures_at(src, cursor) {
                let (Some(full), Some(lhs), Some(sep), Some(raw_val)) =
                    (cap.get(0), cap.get(1), cap.get(2), cap.get(3))
                else {
                    break;
                };
                let before = src[..full.start()].bytes().next_back();
                if !before.is_some_and(assignment_key_byte)
                    && !already_redacted(raw_val.as_str())
                    && self.sensitive_key(lhs.as_str())
                {
                    let buf = output.get_or_insert_with(|| String::with_capacity(src.len()));
                    buf.push_str(&src[copied..full.start()]);
                    buf.push_str(lhs.as_str());
                    buf.push_str(sep.as_str());
                    buf.push_str(REDACTED);
                    copied = full.end();
                    cursor = full.end();
                    continue;
                }
                cursor = if already_redacted(raw_val.as_str()) {
                    full.end()
                } else {
                    sep.end()
                };
            }
            output.map(|mut buf| {
                buf.push_str(&src[copied..]);
                buf
            })
        };
        match updated {
            Some(buf) => Cow::Owned(buf),
            None => input,
        }
    }

    fn scrub_exact_assignments<'a>(
        &self,
        input: Cow<'a, str>,
        value_pattern: &Regex,
    ) -> Cow<'a, str> {
        let Some(regex) = self.exact_assignment.as_ref() else {
            return input;
        };
        if !input.as_bytes().iter().any(|&b| b == b':' || b == b'=') {
            return input;
        }
        let updated = {
            let src: &str = &input;
            let mut output: Option<String> = None;
            let mut cursor = 0;
            let mut copied = 0;
            while let Some(cap) = regex.captures_at(src, cursor) {
                let (Some(full), Some(key), Some(sep)) = (cap.get(0), cap.get(1), cap.get(2))
                else {
                    break;
                };
                let before = src[..key.start()].bytes().next_back();
                let after = src[key.end()..].bytes().next();
                let valid_key = self
                    .exact_fields
                    .contains(&key.as_str().to_ascii_lowercase());
                if valid_key && !before.is_some_and(identifier) && !after.is_some_and(identifier) {
                    if let Some(value) = value_pattern.find(&src[sep.end()..]) {
                        if !already_redacted(value.as_str()) {
                            let buf =
                                output.get_or_insert_with(|| String::with_capacity(src.len()));
                            buf.push_str(&src[copied..full.start()]);
                            buf.push_str(key.as_str());
                            buf.push_str(sep.as_str());
                            buf.push_str(REDACTED);
                            copied = sep.end() + value.end();
                            cursor = copied;
                            continue;
                        }
                    }
                }
                let step = src[full.start()..].chars().next().map_or(1, char::len_utf8);
                cursor = full.start() + step;
            }
            output.map(|mut buf| {
                buf.push_str(&src[copied..]);
                buf
            })
        };
        match updated {
            Some(buf) => Cow::Owned(buf),
            None => input,
        }
    }

    fn scrub_url(&self, input: &str, p: &Patterns) -> Option<String> {
        let mut parsed = url::Url::parse(input).ok()?;
        parsed.host_str()?;
        if !parsed.username().is_empty() || parsed.password().is_some() {
            parsed.set_username("REDACTED").ok()?;
            parsed.set_password(None).ok()?;
        }
        if let Some(host) = parsed.host_str() {
            let lower_host = host.to_ascii_lowercase();
            let current_path = parsed.path().to_owned();
            if lower_host == "hooks.slack.com" && p.slack_webhook_path.is_match(&current_path) {
                parsed.set_path("/services/[REDACTED]");
            } else if (lower_host == "discord.com"
                || lower_host == "discordapp.com"
                || lower_host.ends_with(".discord.com"))
                && p.discord_webhook_path.is_match(&current_path)
            {
                let next_path = p
                    .discord_webhook_path
                    .replace(&current_path, "${1}[REDACTED]")
                    .into_owned();
                parsed.set_path(&next_path);
            }
        }
        let mut pairs = Vec::new();
        if let Some(query) = parsed.query() {
            for pair in query.split('&') {
                let (raw_key, raw_value) = pair.split_once('=').unwrap_or((pair, ""));
                let key = strict_decode(raw_key, true)?;
                let mut value = strict_decode(raw_value, true)?;
                if key.len() > 128 || self.scrub(&key, false)?.as_ref() != key {
                    continue;
                }
                if self.sensitive_key(&key) || self.scrub(&value, false)?.as_ref() != value {
                    value = REDACTED.into();
                }
                pairs.push((key, value));
            }
        }
        parsed.set_query(None);
        if !pairs.is_empty() {
            parsed.query_pairs_mut().extend_pairs(pairs);
        }
        parsed.set_fragment(None);
        Some(parsed.into())
    }
}

struct Budget {
    nodes: usize,
    bytes: usize,
}
impl Budget {
    fn charge(&mut self, bytes: usize) -> Option<()> {
        self.bytes = self.bytes.checked_add(bytes)?;
        (self.bytes <= MAX_BYTES).then_some(())
    }
}
fn replace_cow<'a>(input: Cow<'a, str>, re: &Regex, replacement: impl Replacer) -> Cow<'a, str> {
    match re.replace_all(&input, replacement) {
        Cow::Borrowed(_) => input,
        Cow::Owned(updated) => Cow::Owned(updated),
    }
}
fn canonical_key(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}
fn identifier(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'-'
}
fn assignment_key_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-')
}
fn bearer_token_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b"._~+/-=".contains(&b)
}
fn already_redacted(val: &str) -> bool {
    val == REDACTED || val == "\"[REDACTED]\"" || val == "'[REDACTED]'" || val == "%5BREDACTED%5D"
}
fn valid_ssn(s: &str) -> bool {
    let bytes = s.as_bytes();
    if bytes.len() != 11 {
        return false;
    }
    let area = &s[0..3];
    let group = &s[4..6];
    let serial = &s[7..11];
    area != "000" && area != "666" && !area.starts_with('9') && group != "00" && serial != "0000"
}
fn strict_decode(s: &str, plus: bool) -> Option<String> {
    for (i, b) in s.bytes().enumerate() {
        if b == b'%'
            && (!s.as_bytes().get(i + 1)?.is_ascii_hexdigit()
                || !s.as_bytes().get(i + 2)?.is_ascii_hexdigit())
        {
            return None;
        }
    }
    let input = if plus {
        s.replace('+', " ")
    } else {
        s.to_owned()
    };
    percent_encoding::percent_decode_str(&input)
        .decode_utf8()
        .ok()
        .map(|s| s.into_owned())
}
fn valid_card(s: &str) -> bool {
    let digits: Vec<_> = s
        .bytes()
        .filter(u8::is_ascii_digit)
        .map(|b| b - b'0')
        .collect();
    if !(13..=19).contains(&digits.len()) || digits.iter().all(|d| *d == digits[0]) {
        return false;
    }
    let sum: u32 = digits
        .iter()
        .rev()
        .enumerate()
        .map(|(i, d)| {
            let n = u32::from(*d) * if i % 2 == 1 { 2 } else { 1 };
            if n > 9 {
                n - 9
            } else {
                n
            }
        })
        .sum();
    sum.is_multiple_of(10)
}
