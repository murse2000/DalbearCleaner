//! Clipboard history model, DPAPI-encrypted persistence and pure helpers.

use serde::{Deserialize, Serialize};
use std::io::Read;
use std::path::{Path, PathBuf};
use windows::Win32::Foundation::{HLOCAL, LocalFree};
use windows::Win32::Security::Cryptography::{
    CRYPT_INTEGER_BLOB, CryptProtectData, CryptUnprotectData,
};
use windows::core::PCWSTR;

pub const MAX_ITEM_CHARS: usize = 100_000;
pub const MAX_FILES: usize = 1000;
pub const MAX_PLAINTEXT_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_FILE_BYTES: u64 = 32 * 1024 * 1024;
const FILE_MAGIC: &[u8] = b"DBCL1";
const PREVIEW_CHARS: usize = 80;
const DETAIL_CHARS: usize = 96;
const DAY_SECS: u64 = 24 * 60 * 60;
const CHOSUNG: [char; 19] = [
    'ㄱ', 'ㄲ', 'ㄴ', 'ㄷ', 'ㄸ', 'ㄹ', 'ㅁ', 'ㅂ', 'ㅃ', 'ㅅ', 'ㅆ', 'ㅇ', 'ㅈ', 'ㅉ', 'ㅊ', 'ㅋ',
    'ㅌ', 'ㅍ', 'ㅎ',
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClipKind {
    Text,
    Link,
    Files,
    Image,
}

impl ClipKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Text => "텍스트",
            Self::Link => "링크",
            Self::Files => "파일",
            Self::Image => "이미지",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ClipboardImage {
    /// PNG bytes encoded with standard base64.
    pub png_base64: String,
    pub width: u32,
    pub height: u32,
    pub bytes: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ClipItem {
    pub id: u64,
    pub kind: ClipKind,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub files: Vec<String>,
    #[serde(default)]
    pub image: Option<ClipboardImage>,
    pub created_at: u64,
    #[serde(default)]
    pub time: String,
    #[serde(default)]
    pub pinned: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ClipboardHistory {
    pub items: Vec<ClipItem>,
    pub next_id: u64,
}

impl ClipboardHistory {
    fn allocate_id(&mut self) -> u64 {
        if self.next_id == 0 {
            self.next_id = self
                .items
                .iter()
                .map(|i| i.id)
                .max()
                .unwrap_or(0)
                .saturating_add(1);
        }
        let id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);
        id
    }

    /// Record copied text (links are classified automatically). Returns false for empty text.
    pub fn push_text(&mut self, text: &str, time: &str, now: u64) -> bool {
        let text = sanitize_text(text);
        if text.trim().is_empty() {
            return false;
        }
        let kind = if is_url(&text) {
            ClipKind::Link
        } else {
            ClipKind::Text
        };
        self.push(ClipItem {
            id: 0,
            kind,
            text,
            files: Vec::new(),
            image: None,
            created_at: now,
            time: time.to_string(),
            pinned: false,
        });
        true
    }

    /// Record copied file paths. Returns false when there are no usable paths.
    pub fn push_files(&mut self, files: &[String], time: &str, now: u64) -> bool {
        let files: Vec<String> = files
            .iter()
            .filter(|p| !p.trim().is_empty())
            .take(MAX_FILES)
            .cloned()
            .collect();
        if files.is_empty() {
            return false;
        }
        self.push(ClipItem {
            id: 0,
            kind: ClipKind::Files,
            text: String::new(),
            files,
            image: None,
            created_at: now,
            time: time.to_string(),
            pinned: false,
        });
        true
    }

    /// Record a copied image (PNG stored as base64 inside the history file).
    pub fn push_image(&mut self, image: ClipboardImage, time: &str, now: u64) -> bool {
        if image.png_base64.is_empty()
            || image.width == 0
            || image.height == 0
            || image.width > crate::clipboard_image::MAX_IMAGE_DIM
            || image.height > crate::clipboard_image::MAX_IMAGE_DIM
        {
            return false;
        }
        self.push(ClipItem {
            id: 0,
            kind: ClipKind::Image,
            text: String::new(),
            files: Vec::new(),
            image: Some(image),
            created_at: now,
            time: time.to_string(),
            pinned: false,
        });
        true
    }

    fn push(&mut self, mut item: ClipItem) {
        let mut pinned = item.pinned;
        if let Some(pos) = self.items.iter().position(|it| {
            it.kind == item.kind
                && it.text == item.text
                && it.files == item.files
                && it.image == item.image
        }) {
            let old = self.items.remove(pos);
            pinned = old.pinned;
        }
        item.pinned = pinned;
        item.id = self.allocate_id();
        self.items.insert(0, item);
    }

    /// Drop expired unpinned items and trim the total count to `max_items`
    /// (pinned items are never removed automatically).
    pub fn prune(&mut self, now: u64, retention_days: u32, max_items: u32) {
        if retention_days > 0 {
            let limit = retention_days as u64 * DAY_SECS;
            self.items
                .retain(|it| it.pinned || now.saturating_sub(it.created_at) < limit);
        }
        let max_items = max_items as usize;
        while self.items.len() > max_items {
            match self.items.iter().rposition(|it| !it.pinned) {
                Some(pos) => {
                    self.items.remove(pos);
                }
                None => break,
            }
        }
    }

    /// Keep at most `max_images` image items by dropping the oldest unpinned
    /// images (pinned images are never removed automatically).
    pub fn enforce_image_limit(&mut self, max_images: u32) -> bool {
        let max_images = max_images as usize;
        let mut removed = false;
        while self
            .items
            .iter()
            .filter(|it| it.kind == ClipKind::Image)
            .count()
            > max_images
        {
            match self
                .items
                .iter()
                .rposition(|it| it.kind == ClipKind::Image && !it.pinned)
            {
                Some(pos) => {
                    self.items.remove(pos);
                    removed = true;
                }
                None => break,
            }
        }
        removed
    }

    /// Remove the oldest unpinned items until the serialized JSON fits `max_bytes`.
    pub fn trim_to_budget(&mut self, max_bytes: usize) -> bool {
        let mut removed = false;
        loop {
            let len = serialized_len(self);
            if len <= max_bytes {
                break;
            }
            let excess = len - max_bytes;
            // Estimate how many of the oldest unpinned items cover the excess so
            // the history is usually re-serialized only once or twice.
            let mut freed = 0usize;
            let mut count = 0usize;
            for item in self.items.iter().rev().filter(|it| !it.pinned) {
                freed += item_estimate(item);
                count += 1;
                if freed >= excess {
                    break;
                }
            }
            if count == 0 {
                break;
            }
            let mut to_remove = count;
            let mut index = self.items.len();
            while to_remove > 0 && index > 0 {
                index -= 1;
                if !self.items[index].pinned {
                    self.items.remove(index);
                    to_remove -= 1;
                    removed = true;
                }
            }
        }
        removed
    }

    pub fn enforce_budget(&mut self) -> bool {
        self.trim_to_budget(MAX_PLAINTEXT_BYTES)
    }

    pub fn toggle_pin(&mut self, id: u64) -> Option<bool> {
        let item = self.items.iter_mut().find(|it| it.id == id)?;
        item.pinned = !item.pinned;
        Some(item.pinned)
    }

    pub fn remove(&mut self, id: u64) -> bool {
        let before = self.items.len();
        self.items.retain(|it| it.id != id);
        self.items.len() != before
    }

    pub fn clear(&mut self) {
        self.items.clear();
    }

    pub fn item(&self, id: u64) -> Option<&ClipItem> {
        self.items.iter().find(|it| it.id == id)
    }

    /// Item ids matching `query`, newest first. A pure consonant query uses
    /// Korean chosung search (`ㄱㅈㅅ` matches `견적서`).
    pub fn filtered_ids(&self, query: &str) -> Vec<u64> {
        let query = query.trim();
        if query.is_empty() {
            return self.items.iter().map(|it| it.id).collect();
        }
        self.items
            .iter()
            .filter(|it| matches_query(it, query))
            .map(|it| it.id)
            .collect()
    }

    fn normalize_after_load(&mut self) {
        let max_id = self.items.iter().map(|i| i.id).max().unwrap_or(0);
        if self.next_id <= max_id {
            self.next_id = max_id.saturating_add(1);
        }
        if self.next_id == 0 {
            self.next_id = 1;
        }
        let mut seen = std::collections::HashSet::new();
        self.items.retain(|it| seen.insert(it.id));
    }
}

fn item_estimate(item: &ClipItem) -> usize {
    let files: usize = item.files.iter().map(|path| path.len() + 4).sum();
    let image = item
        .image
        .as_ref()
        .map(|img| img.png_base64.len() + 64)
        .unwrap_or(0);
    item.text.len() + files + image + 96
}

fn serialized_len(history: &ClipboardHistory) -> usize {
    serde_json::to_vec(history)
        .map(|bytes| bytes.len())
        .unwrap_or(usize::MAX)
}

fn sanitize_text(text: &str) -> String {
    let cleaned: String = text.chars().filter(|&c| c != '\0').collect();
    if cleaned.chars().count() <= MAX_ITEM_CHARS {
        cleaned
    } else {
        cleaned.chars().take(MAX_ITEM_CHARS).collect()
    }
}

pub fn is_url(text: &str) -> bool {
    let t = text.trim();
    if t.chars().any(|c| c.is_whitespace()) {
        return false;
    }
    let rest = t
        .strip_prefix("https://")
        .or_else(|| t.strip_prefix("http://"));
    rest.is_some_and(|r| !r.is_empty() && !r.starts_with('/'))
}

pub fn chosung(text: &str) -> String {
    text.chars()
        .map(|ch| {
            let code = ch as u32;
            if (0xAC00..=0xD7A3).contains(&code) {
                CHOSUNG[((code - 0xAC00) / 588) as usize]
            } else {
                ch
            }
        })
        .collect()
}

pub fn query_is_chosung(query: &str) -> bool {
    let mut any = false;
    for ch in query.chars().filter(|c| !c.is_whitespace()) {
        if !('ㄱ'..='ㅎ').contains(&ch) {
            return false;
        }
        any = true;
    }
    any
}

fn haystack(item: &ClipItem) -> String {
    match item.kind {
        ClipKind::Files => item.files.join("\n"),
        ClipKind::Image => match &item.image {
            Some(image) => format!("이미지 {}×{}", image.width, image.height),
            None => "이미지".to_string(),
        },
        ClipKind::Text | ClipKind::Link => item.text.clone(),
    }
}

pub fn matches_query(item: &ClipItem, query: &str) -> bool {
    let query = query.trim();
    if query.is_empty() {
        return true;
    }
    let haystack = haystack(item);
    if query_is_chosung(query) {
        let needle: String = query.chars().filter(|c| !c.is_whitespace()).collect();
        let hay: String = chosung(&haystack)
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect();
        hay.contains(&needle)
    } else {
        haystack.to_lowercase().contains(&query.to_lowercase())
    }
}

pub fn file_name(path: &str) -> String {
    Path::new(path)
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string())
}

fn truncate_display(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max_chars).collect();
    out.push('…');
    out
}

/// One-line list column text.
pub fn preview(item: &ClipItem) -> String {
    if item.kind == ClipKind::Files {
        let first = item.files.first().map(|p| file_name(p)).unwrap_or_default();
        if item.files.len() > 1 {
            format!(
                "파일 {}개 · {} 외 {}",
                item.files.len(),
                first,
                item.files.len() - 1
            )
        } else {
            format!("파일 1개 · {first}")
        }
    } else if item.kind == ClipKind::Image {
        match &item.image {
            Some(image) => format!(
                "이미지 {}×{} · {}",
                image.width,
                image.height,
                crate::clipboard_image::format_image_size(image.bytes)
            ),
            None => "이미지".to_string(),
        }
    } else {
        let single = item.text.split_whitespace().collect::<Vec<_>>().join(" ");
        truncate_display(&single, PREVIEW_CHARS)
    }
}

/// Longer preview shown under the list for the selected item.
pub fn detail_text(item: &ClipItem) -> String {
    if item.kind == ClipKind::Files {
        truncate_display(&item.files.join("  ·  "), DETAIL_CHARS)
    } else if item.kind == ClipKind::Image {
        preview(item)
    } else {
        let single = item.text.split_whitespace().collect::<Vec<_>>().join(" ");
        truncate_display(&single, DETAIL_CHARS)
    }
}

pub fn display_time(item: &ClipItem, now: u64) -> String {
    let diff = now.saturating_sub(item.created_at);
    if diff < 60 {
        "방금 전".to_string()
    } else if diff < 3600 {
        format!("{}분 전", diff / 60)
    } else if diff < DAY_SECS {
        format!("{}시간 전", diff / 3600)
    } else if diff < 2 * DAY_SECS {
        "어제".to_string()
    } else {
        item.time
            .get(5..16)
            .map(str::to_string)
            .unwrap_or_else(|| item.time.clone())
    }
}

/// True when any line looks like a payment card number (Luhn) or a Korean
/// resident registration number. Such clipboard text is not recorded.
pub fn is_sensitive_text(text: &str) -> bool {
    text.lines().any(|line| {
        let trimmed = line.trim();
        if is_card_line(trimmed) || is_rrn_line(trimmed) {
            return true;
        }
        line.split_whitespace().any(|token| {
            let token = token.trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '-');
            is_rrn_line(token) || is_card_line(token)
        })
    })
}

/// Mask account/phone-like hyphenated numbers (keep the last 4 digits) and
/// OTP-like numbers next to verification keywords (keep the last 2 digits).
/// Returns `None` when nothing needed masking.
pub fn mask_financial_text(text: &str) -> Option<String> {
    let mut changed = false;
    let mut lines: Vec<String> = Vec::new();
    for line in text.split('\n') {
        let masked = mask_financial_line(line);
        changed |= masked != line;
        lines.push(masked);
    }
    changed.then(|| lines.join("\n"))
}

fn mask_financial_line(line: &str) -> String {
    let lower = line.to_lowercase();
    let otp_context = [
        "인증번호",
        "인증 번호",
        "인증코드",
        "인증 코드",
        "보안코드",
        "보안 코드",
        "otp",
        "verification code",
    ]
    .iter()
    .any(|keyword| lower.contains(keyword));
    let mut out = String::with_capacity(line.len());
    for chunk in line.split_inclusive(char::is_whitespace) {
        let core = chunk.trim_end_matches(char::is_whitespace);
        let suffix = &chunk[core.len()..];
        let masked = mask_financial_token(core, otp_context);
        out.push_str(&masked);
        out.push_str(suffix);
    }
    out
}

fn mask_financial_token(token: &str, otp_context: bool) -> String {
    let trimmed = token.trim_matches(|c: char| {
        matches!(
            c,
            '.' | ',' | '(' | ')' | '[' | ']' | ':' | ';' | '"' | '\''
        )
    });
    if trimmed.is_empty() {
        return token.to_string();
    }
    let start = token.find(trimmed).unwrap_or(0);
    let end = start + trimmed.len();
    let masked = if let Some(masked) = mask_hyphen_number(trimmed) {
        masked
    } else if otp_context {
        mask_otp_digits(trimmed).unwrap_or_else(|| trimmed.to_string())
    } else {
        trimmed.to_string()
    };
    if masked == trimmed {
        return token.to_string();
    }
    format!("{}{}{}", &token[..start], masked, &token[end..])
}

/// `110-123-456789` -> `***-***-**6789` (at least 3 groups, 10-16 digits).
fn mask_hyphen_number(token: &str) -> Option<String> {
    if !token.contains('-') || !token.chars().all(|c| c.is_ascii_digit() || c == '-') {
        return None;
    }
    let groups: Vec<&str> = token.split('-').collect();
    if !(3..=5).contains(&groups.len()) {
        return None;
    }
    if groups
        .iter()
        .any(|g| g.is_empty() || g.len() > 8 || !g.bytes().all(|b| b.is_ascii_digit()))
    {
        return None;
    }
    let digits: usize = groups.iter().map(|g| g.len()).sum();
    if !(10..=16).contains(&digits) {
        return None;
    }
    let keep = 4usize;
    let mut seen_from_end = 0usize;
    let mut out = String::with_capacity(token.len());
    for ch in token.chars().rev() {
        if ch == '-' {
            out.push('-');
        } else if seen_from_end < keep {
            out.push(ch);
            seen_from_end += 1;
        } else {
            out.push('*');
        }
    }
    Some(out.chars().rev().collect())
}

/// 4-8 digit verification code -> keep last 2 digits, mask the rest.
fn mask_otp_digits(token: &str) -> Option<String> {
    if !(4..=8).contains(&token.len()) || !token.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let keep = 2usize;
    let masked = token
        .chars()
        .rev()
        .enumerate()
        .map(|(i, ch)| if i < keep { ch } else { '*' })
        .collect::<String>()
        .chars()
        .rev()
        .collect();
    Some(masked)
}

/// Mask card numbers (keep last 4 digits) and Korean RRNs (keep first 6
/// digits) instead of dropping the whole item. Returns `None` when nothing
/// needed masking.
pub fn mask_sensitive_text(text: &str) -> Option<String> {
    let mut changed = false;
    let mut lines = Vec::new();
    for line in text.split('\n') {
        let masked = mask_sensitive_line(line);
        if masked != line {
            changed = true;
        }
        lines.push(masked);
    }
    changed.then(|| lines.join("\n"))
}

fn mask_sensitive_line(line: &str) -> String {
    let trimmed = line.trim();
    if !trimmed.is_empty() && (is_card_line(trimmed) || is_rrn_line(trimmed)) {
        let masked = if is_card_line(trimmed) {
            mask_digits_keep_tail(trimmed, 4)
        } else {
            mask_digits_keep_head(trimmed, 6)
        };
        if let Some(start) = line.find(trimmed) {
            let mut out = String::with_capacity(line.len());
            out.push_str(&line[..start]);
            out.push_str(&masked);
            out.push_str(&line[start + trimmed.len()..]);
            return out;
        }
    }
    let mut out = String::with_capacity(line.len());
    for chunk in line.split_inclusive(char::is_whitespace) {
        let core = chunk.trim_end_matches(char::is_whitespace);
        let suffix = &chunk[core.len()..];
        let token = core.trim_matches(|c: char| {
            matches!(
                c,
                '.' | ',' | '(' | ')' | '[' | ']' | ':' | ';' | '"' | '\''
            )
        });
        if !token.is_empty() && (is_card_line(token) || is_rrn_line(token)) {
            let masked = if is_card_line(token) {
                mask_digits_keep_tail(token, 4)
            } else {
                mask_digits_keep_head(token, 6)
            };
            if let Some(start) = core.find(token) {
                out.push_str(&core[..start]);
                out.push_str(&masked);
                out.push_str(&core[start + token.len()..]);
                out.push_str(suffix);
                continue;
            }
        }
        out.push_str(chunk);
    }
    out
}

fn mask_digits_keep_tail(token: &str, keep: usize) -> String {
    let total = token.chars().filter(|c| c.is_ascii_digit()).count();
    let hide = total.saturating_sub(keep);
    let mut seen = 0usize;
    token
        .chars()
        .map(|ch| {
            if ch.is_ascii_digit() {
                seen += 1;
                if seen <= hide { '*' } else { ch }
            } else {
                ch
            }
        })
        .collect()
}

fn mask_digits_keep_head(token: &str, keep: usize) -> String {
    let mut seen = 0usize;
    token
        .chars()
        .map(|ch| {
            if ch.is_ascii_digit() {
                seen += 1;
                if seen <= keep { ch } else { '*' }
            } else {
                ch
            }
        })
        .collect()
}

/// Replace case-insensitive (ASCII) occurrences of user-defined words with `*`.
pub fn mask_custom_words(text: &str, words: &[String]) -> Option<String> {
    let mut out = text.to_string();
    let mut changed = false;
    for word in words {
        let word = word.trim();
        if word.is_empty() {
            continue;
        }
        let stars = "*".repeat(word.chars().count());
        let mut search_from = 0usize;
        while search_from < out.len() {
            let Some((rel_start, rel_end)) = find_ignore_ascii_case(&out[search_from..], word)
            else {
                break;
            };
            let start = search_from + rel_start;
            let end = search_from + rel_end;
            if out[start..end] != stars {
                out.replace_range(start..end, &stars);
                changed = true;
            }
            search_from = start + stars.len();
        }
    }
    changed.then_some(out)
}

fn find_ignore_ascii_case(haystack: &str, needle: &str) -> Option<(usize, usize)> {
    let needle_chars: Vec<char> = needle.chars().collect();
    if needle_chars.is_empty() || needle_chars.len() > haystack.chars().count() {
        return None;
    }
    for (start, _) in haystack.char_indices() {
        let mut end = start;
        let mut ok = true;
        let mut iter = haystack[start..].chars();
        for &nc in &needle_chars {
            match iter.next() {
                Some(hc) if hc.eq_ignore_ascii_case(&nc) => end += hc.len_utf8(),
                _ => {
                    ok = false;
                    break;
                }
            }
        }
        if ok {
            return Some((start, end));
        }
    }
    None
}

fn is_card_line(line: &str) -> bool {
    let line = line.trim();
    if line.len() < 13 || line.len() > 32 {
        return false;
    }
    if !line
        .chars()
        .all(|c| c.is_ascii_digit() || c == '-' || c == ' ')
    {
        return false;
    }
    let digits: Vec<u32> = line.chars().filter_map(|c| c.to_digit(10)).collect();
    (13..=19).contains(&digits.len()) && luhn_valid(&digits)
}

fn luhn_valid(digits: &[u32]) -> bool {
    let mut sum = 0u32;
    let parity = digits.len() % 2;
    for (i, &d) in digits.iter().enumerate() {
        let mut value = d;
        if i % 2 == parity {
            value *= 2;
            if value > 9 {
                value -= 9;
            }
        }
        sum += value;
    }
    sum.is_multiple_of(10)
}

fn is_rrn_line(line: &str) -> bool {
    let line = line.trim();
    if let Some((front, back)) = line.split_once('-') {
        if back.contains('-') {
            return false;
        }
        return front.len() == 6
            && back.len() == 7
            && front.bytes().all(|b| b.is_ascii_digit())
            && back.bytes().all(|b| b.is_ascii_digit())
            && valid_rrn_parts(front, back);
    }
    if line.len() == 13 && line.bytes().all(|b| b.is_ascii_digit()) {
        return valid_rrn_parts(&line[..6], &line[6..]);
    }
    false
}

fn valid_rrn_parts(front: &str, back: &str) -> bool {
    let month: u32 = front[2..4].parse().unwrap_or(0);
    let day: u32 = front[4..6].parse().unwrap_or(0);
    let gender = back.as_bytes().first().copied().unwrap_or(0);
    (1..=12).contains(&month) && (1..=31).contains(&day) && (b'1'..=b'8').contains(&gender)
}

pub fn history_path() -> PathBuf {
    crate::config::data_dir().join("clipboard.bin")
}

pub fn load() -> ClipboardHistory {
    let path = history_path();
    match load_from(&path) {
        Ok(history) => history,
        Err(err) => {
            if path.exists() {
                crate::log::warn(&format!("클립보드 기록을 불러오지 못했습니다: {err}"));
            }
            ClipboardHistory::default()
        }
    }
}

pub fn load_from(path: &Path) -> Result<ClipboardHistory, String> {
    let file = std::fs::File::open(path).map_err(|e| format!("클립보드 기록 읽기 실패: {e}"))?;
    let mut limited = file.take(MAX_FILE_BYTES + 1);
    let mut bytes = Vec::new();
    limited
        .read_to_end(&mut bytes)
        .map_err(|e| format!("클립보드 기록 읽기 실패: {e}"))?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err("클립보드 기록 파일이 너무 큽니다".to_string());
    }
    let Some(cipher) = bytes.strip_prefix(FILE_MAGIC) else {
        return Err("클립보드 기록 파일 형식이 아닙니다".to_string());
    };
    let plain = dpapi_unprotect(cipher)?;
    let text =
        String::from_utf8(plain).map_err(|_| "클립보드 기록이 UTF-8이 아닙니다".to_string())?;
    let mut history: ClipboardHistory =
        serde_json::from_str(&text).map_err(|e| format!("클립보드 기록 파싱 실패: {e}"))?;
    history.normalize_after_load();
    Ok(history)
}

pub fn save(history: &ClipboardHistory) -> Result<(), String> {
    save_to(&history_path(), history)
}

pub fn save_to(path: &Path, history: &ClipboardHistory) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("클립보드 기록 폴더 생성 실패: {e}"))?;
    }
    let plain =
        serde_json::to_vec(history).map_err(|e| format!("클립보드 기록 직렬화 실패: {e}"))?;
    if plain.len() > MAX_PLAINTEXT_BYTES {
        return Err("클립보드 기록이 너무 큽니다".to_string());
    }
    let cipher = dpapi_protect(&plain)?;
    let mut bytes = Vec::with_capacity(FILE_MAGIC.len() + cipher.len());
    bytes.extend_from_slice(FILE_MAGIC);
    bytes.extend_from_slice(&cipher);
    let tmp = path.with_extension("bin.tmp");
    std::fs::write(&tmp, &bytes).map_err(|e| format!("클립보드 기록 파일 쓰기 실패: {e}"))?;
    std::fs::rename(&tmp, path).map_err(|e| format!("클립보드 기록 파일 교체 실패: {e}"))?;
    Ok(())
}

pub(crate) fn dpapi_protect(plain: &[u8]) -> Result<Vec<u8>, String> {
    let input = CRYPT_INTEGER_BLOB {
        cbData: plain.len() as u32,
        pbData: plain.as_ptr() as *mut u8,
    };
    let mut output = CRYPT_INTEGER_BLOB::default();
    unsafe {
        CryptProtectData(&input, PCWSTR::null(), None, None, None, 0, &mut output)
            .map_err(|e| format!("기록 암호화 실패: {e}"))?;
    }
    Ok(copy_and_free_blob(&output))
}

pub(crate) fn dpapi_unprotect(cipher: &[u8]) -> Result<Vec<u8>, String> {
    let input = CRYPT_INTEGER_BLOB {
        cbData: cipher.len() as u32,
        pbData: cipher.as_ptr() as *mut u8,
    };
    let mut output = CRYPT_INTEGER_BLOB::default();
    unsafe {
        CryptUnprotectData(&input, None, None, None, None, 0, &mut output)
            .map_err(|e| format!("기록 복호화 실패: {e}"))?;
    }
    Ok(copy_and_free_blob(&output))
}

fn copy_and_free_blob(blob: &CRYPT_INTEGER_BLOB) -> Vec<u8> {
    let bytes = if blob.pbData.is_null() || blob.cbData == 0 {
        Vec::new()
    } else {
        unsafe { std::slice::from_raw_parts(blob.pbData, blob.cbData as usize).to_vec() }
    };
    if !blob.pbData.is_null() {
        unsafe {
            let _ = LocalFree(Some(HLOCAL(blob.pbData as *mut std::ffi::c_void)));
        }
    }
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_text(text: &str, now: u64) -> ClipItem {
        ClipItem {
            id: 1,
            kind: ClipKind::Text,
            text: text.to_string(),
            files: Vec::new(),
            image: None,
            created_at: now,
            time: "2026-12-19 10:00".to_string(),
            pinned: false,
        }
    }

    fn sample_image() -> ClipboardImage {
        ClipboardImage {
            png_base64: "iVBORw0KGgo=".to_string(),
            width: 1920,
            height: 1080,
            bytes: 512 * 1024,
        }
    }

    #[test]
    fn image_limit_removes_oldest_unpinned_images_only() {
        let mut history = ClipboardHistory::default();
        for i in 0..4u8 {
            let image = ClipboardImage {
                png_base64: format!("image-{i}"),
                width: 10,
                height: 10,
                bytes: 10,
            };
            assert!(history.push_image(image, "t", i as u64));
        }
        // Pin the newest image so it survives the limit.
        let pinned_id = history.items[0].id;
        history.toggle_pin(pinned_id);
        // Push a text item to make sure non-image items are never touched.
        history.push_text("text item", "t", 10);
        assert!(history.enforce_image_limit(2));
        let images: Vec<&ClipItem> = history
            .items
            .iter()
            .filter(|it| it.kind == ClipKind::Image)
            .collect();
        assert_eq!(images.len(), 2);
        assert!(images.iter().any(|it| it.id == pinned_id));
        assert!(history.items.iter().any(|it| it.kind == ClipKind::Text));
        // Not over the limit -> unchanged.
        assert!(!history.enforce_image_limit(2));
        // Zero limit removes all unpinned images but keeps pinned ones.
        assert!(history.enforce_image_limit(0));
        assert_eq!(
            history
                .items
                .iter()
                .filter(|it| it.kind == ClipKind::Image)
                .count(),
            1
        );
    }

    #[test]
    fn push_image_formats_preview_searches_and_dedupes() {
        let mut history = ClipboardHistory::default();
        let image = sample_image();
        assert!(!history.push_image(
            ClipboardImage {
                png_base64: String::new(),
                ..image.clone()
            },
            "t",
            1
        ));
        assert!(history.push_image(image.clone(), "2026-12-19 10:00", 10));
        assert_eq!(history.items[0].kind, ClipKind::Image);
        assert_eq!(preview(&history.items[0]), "이미지 1920×1080 · 512 KB");
        assert_eq!(detail_text(&history.items[0]), "이미지 1920×1080 · 512 KB");
        assert_eq!(history.filtered_ids("이미지").len(), 1);
        assert_eq!(history.filtered_ids("1920").len(), 1); // dimensions in haystack
        assert_eq!(history.filtered_ids("ㅇㅁㅈ").len(), 1);

        history.push_text("plain", "2026-12-19 10:01", 11);
        assert!(history.push_image(image.clone(), "2026-12-19 10:02", 12));
        assert_eq!(history.items.len(), 2);
        assert_eq!(history.items[0].kind, ClipKind::Image);
        assert_eq!(history.items[0].created_at, 12);
        assert_eq!(history.items[1].text, "plain");
    }

    #[test]
    fn push_classifies_links_and_dedupes_keeping_pin() {
        let mut history = ClipboardHistory::default();
        assert!(history.push_text("견적서 작성", "2026-12-19 10:00", 100));
        assert!(history.push_text("https://example.com/a", "2026-12-19 10:01", 101));
        assert!(!history.push_text("   ", "2026-12-19 10:02", 102));
        assert_eq!(history.items.len(), 2);
        assert_eq!(history.items[0].kind, ClipKind::Link);
        assert_eq!(history.items[1].kind, ClipKind::Text);
        let first_id = history.items[0].id;
        let old_id = history.items[1].id;
        assert_ne!(first_id, old_id);
        assert_eq!(history.toggle_pin(old_id), Some(true));

        assert!(history.push_text("견적서 작성", "2026-12-19 10:03", 103));
        assert_eq!(history.items.len(), 2);
        assert_eq!(history.items[0].text, "견적서 작성");
        assert!(history.items[0].pinned, "duplicate keeps its pin");
        assert_eq!(history.items[1].text, "https://example.com/a");
    }

    #[test]
    fn push_files_records_paths_and_rejects_empty() {
        let mut history = ClipboardHistory::default();
        assert!(!history.push_files(&[], "t", 1));
        let files = vec![
            r"C:\Users\me\report.pdf".to_string(),
            r"D:\data\sheet.xlsx".to_string(),
        ];
        assert!(history.push_files(&files, "2026-12-19 10:00", 10));
        assert_eq!(history.items[0].kind, ClipKind::Files);
        assert_eq!(history.items[0].files, files);
        assert!(preview(&history.items[0]).contains("파일 2개"));
        assert!(preview(&history.items[0]).contains("report.pdf"));
        assert!(detail_text(&history.items[0]).contains("sheet.xlsx"));
    }

    #[test]
    fn sanitize_truncates_to_max_chars_and_strips_nul() {
        let mut history = ClipboardHistory::default();
        let long = format!("a\0{}", "가".repeat(MAX_ITEM_CHARS + 10));
        assert!(history.push_text(&long, "t", 1));
        let text = &history.items[0].text;
        assert!(!text.contains('\0'));
        assert_eq!(text.chars().count(), MAX_ITEM_CHARS);
    }

    #[test]
    fn prune_drops_expired_unpinned_and_keeps_pinned() {
        let mut history = ClipboardHistory::default();
        let now = 300 * DAY_SECS;
        history.push_text("old unpinned", "t", now - 91 * DAY_SECS);
        history.push_text("old pinned", "t", now - 200 * DAY_SECS);
        history.push_text("fresh", "t", now - 10 * DAY_SECS);
        let pinned_id = history
            .items
            .iter()
            .find(|i| i.text == "old pinned")
            .unwrap()
            .id;
        history.toggle_pin(pinned_id);
        history.prune(now, 90, 1000);
        let texts: Vec<&str> = history.items.iter().map(|i| i.text.as_str()).collect();
        assert!(texts.contains(&"old pinned"));
        assert!(texts.contains(&"fresh"));
        assert!(!texts.contains(&"old unpinned"));

        history.prune(now, 0, 2);
        assert_eq!(history.items.len(), 2);
        assert!(history.items.iter().any(|i| i.text == "old pinned"));
    }

    #[test]
    fn prune_max_items_removes_oldest_unpinned_first() {
        let mut history = ClipboardHistory::default();
        for i in 0..5 {
            history.push_text(&format!("item {i}"), "t", 100 + i as u64);
        }
        // Oldest is "item 0" (lowest created_at, last in list).
        let oldest_id = history.items.last().unwrap().id;
        history.toggle_pin(oldest_id);
        history.prune(u64::MAX / 2, 0, 2);
        assert_eq!(history.items.len(), 2);
        assert!(history.items.iter().any(|i| i.id == oldest_id));
        assert_eq!(history.items[0].text, "item 4");
    }

    #[test]
    fn trim_to_budget_removes_oldest_unpinned_until_fit() {
        let mut history = ClipboardHistory::default();
        for i in 0..10 {
            history.push_text(&format!("{i:02}-{}", "x".repeat(60)), "t", i as u64);
        }
        let pinned_id = history.items[8].id; // item 01
        history.toggle_pin(pinned_id);
        assert!(history.trim_to_budget(500));
        assert!(serialized_len(&history) <= 500);
        assert!(history.items.len() < 10);
        assert!(history.items.iter().any(|i| i.id == pinned_id));
        assert!(history.items.iter().all(|i| !i.text.starts_with("00-")));
        assert_eq!(history.items[0].text, format!("09-{}", "x".repeat(60)));
    }

    #[test]
    fn chosung_search_matches_and_normal_search_is_case_insensitive() {
        let mut history = ClipboardHistory::default();
        history.push_text("견적서 작성", "t", 3);
        history.push_text("Hello World", "t", 2);
        history.push_text(r"C:\Docs\견적서.pdf", "t", 1);
        let ids = history.filtered_ids("ㄱㅈㅅ");
        assert_eq!(ids.len(), 2);
        let ids = history.filtered_ids("hello");
        assert_eq!(ids.len(), 1);
        let ids = history.filtered_ids("  ");
        assert_eq!(ids.len(), 3);
        assert_eq!(chosung("견적서"), "ㄱㅈㅅ");
        assert!(query_is_chosung("ㄱ ㅈㅅ"));
        assert!(!query_is_chosung("견적"));
        assert!(!query_is_chosung("abc"));
        assert_eq!(history.filtered_ids("없는검색"), Vec::<u64>::new());
    }

    #[test]
    fn filtered_ids_matches_file_path_and_name() {
        let mut history = ClipboardHistory::default();
        history.push_files(
            &[r"C:\Users\me\보고서.hwp".to_string()],
            "2026-12-19 10:00",
            10,
        );
        assert_eq!(history.filtered_ids("보고서").len(), 1);
        assert_eq!(history.filtered_ids("ㅂㄱㅅ").len(), 1);
        assert_eq!(history.filtered_ids("users").len(), 1);
        assert!(history.filtered_ids("없음").is_empty());
    }

    #[test]
    fn pin_remove_and_clear_update_history() {
        let mut history = ClipboardHistory::default();
        history.push_text("a", "t", 1);
        history.push_text("b", "t", 2);
        let id = history.items[0].id;
        assert_eq!(history.toggle_pin(id), Some(true));
        assert_eq!(history.toggle_pin(id), Some(false));
        assert_eq!(history.toggle_pin(999), None);
        assert!(history.remove(id));
        assert!(!history.remove(id));
        assert_eq!(history.items.len(), 1);
        history.clear();
        assert!(history.items.is_empty());
        assert!(history.push_text("c", "t", 3));
        let next = history.items[0].id;
        assert!(next > id, "ids keep increasing after clear");
    }

    #[test]
    fn sensitive_patterns_detect_cards_and_rrns() {
        assert!(is_sensitive_text("4532015112830366"));
        assert!(is_sensitive_text("4532-0151-1283-0366"));
        assert!(is_sensitive_text("4532 0151 1283 0366"));
        assert!(is_sensitive_text("900101-1234567"));
        assert!(is_sensitive_text("9001011234567"));
        assert!(is_sensitive_text("주민번호 900101-1234567 입니다"));
        assert!(!is_sensitive_text("1234567890123")); // not Luhn, invalid date? 12/34 invalid
        assert!(!is_sensitive_text("1234567890123456")); // not Luhn
        assert!(!is_sensitive_text("https://example.com/1234-5678"));
        assert!(!is_sensitive_text("2026-12-19 회의록"));
        assert!(!is_sensitive_text("hello"));
    }

    #[test]
    fn sensitive_text_masking_keeps_card_tail_and_rrn_head() {
        assert_eq!(
            mask_sensitive_text("카드 4532-0151-1283-0366 결제"),
            Some("카드 ****-****-****-0366 결제".to_string())
        );
        assert_eq!(
            mask_sensitive_text("4532 0151 1283 0366"),
            Some("**** **** **** 0366".to_string())
        );
        assert_eq!(
            mask_sensitive_text("주민번호 900101-1234567 입니다"),
            Some("주민번호 900101-******* 입니다".to_string())
        );
        assert_eq!(
            mask_sensitive_text("9001011234567"),
            Some("900101*******".to_string())
        );
        // Multi-line text is preserved and unrelated lines are untouched.
        assert_eq!(
            mask_sensitive_text("first\n900101-1234567\nlast"),
            Some("first\n900101-*******\nlast".to_string())
        );
        assert_eq!(mask_sensitive_text("hello 1234-5678"), None);
        assert_eq!(mask_sensitive_text(""), None);
    }

    #[test]
    fn custom_words_mask_case_insensitively_and_preserve_length() {
        let words = vec!["secret".to_string(), "비밀".to_string()];
        assert_eq!(
            mask_custom_words("My Secret and SECRET 값", &words),
            Some("My ****** and ****** 값".to_string())
        );
        assert_eq!(
            mask_custom_words("비밀번호는 비밀", &words),
            Some("**번호는 **".to_string())
        );
        assert_eq!(mask_custom_words("nothing here", &words), None);
        assert_eq!(mask_custom_words("secret", &[]), None);
        // Already-masked text is not reported as changed and does not loop.
        assert_eq!(mask_custom_words("******", &words), None);
    }

    #[test]
    fn financial_masking_hides_account_and_otp_digits() {
        assert_eq!(
            mask_financial_text("계좌 110-123-456789 로 입금"),
            Some("계좌 ***-***-**6789 로 입금".to_string())
        );
        assert_eq!(
            mask_financial_text("연락처 010-1234-5678 부탁해"),
            Some("연락처 ***-****-5678 부탁해".to_string())
        );
        assert_eq!(
            mask_financial_text("인증번호 123456 입력하세요"),
            Some("인증번호 ****56 입력하세요".to_string())
        );
        assert_eq!(
            mask_financial_text("OTP: [654321]"),
            Some("OTP: [****21]".to_string())
        );
        // Standalone digits without verification context are left untouched.
        assert_eq!(mask_financial_text("주문번호 123456"), None);
        assert_eq!(mask_financial_text("2026-12-20 회의"), None);
        assert_eq!(mask_financial_text("hello world"), None);
        // Short or malformed hyphen numbers are not treated as accounts.
        assert_eq!(mask_financial_text("1-2-3"), None);
        assert_eq!(mask_financial_text("12345678901234567890"), None);
    }

    #[test]
    fn url_detection_rules() {
        assert!(is_url("https://example.com"));
        assert!(is_url("  http://a.b/c?d=1 "));
        assert!(!is_url("https://"));
        assert!(!is_url("https:///path"));
        assert!(!is_url("ftp://example.com"));
        assert!(!is_url("https://a b.com"));
    }

    #[test]
    fn preview_detail_and_time_formatting() {
        let mut item = sample_text("line one\nline two   with spaces", 100);
        assert_eq!(preview(&item), "line one line two with spaces");
        assert_eq!(detail_text(&item), "line one line two with spaces");
        let long = "가".repeat(200);
        item.text = long;
        assert!(preview(&item).ends_with('…'));
        assert_eq!(preview(&item).chars().count(), PREVIEW_CHARS + 1);

        let now = 3 * DAY_SECS + 1000;
        item.created_at = now - 10;
        assert_eq!(display_time(&item, now), "방금 전");
        item.created_at = now - 125;
        assert_eq!(display_time(&item, now), "2분 전");
        item.created_at = now - 7300;
        assert_eq!(display_time(&item, now), "2시간 전");
        item.created_at = now - DAY_SECS - 10;
        assert_eq!(display_time(&item, now), "어제");
        item.created_at = now - 3 * DAY_SECS;
        assert_eq!(display_time(&item, now), "12-19 10:00");
    }

    #[test]
    fn save_and_load_roundtrip_with_dpapi() {
        let dir = std::env::temp_dir().join(format!("dalbear-clipboard-{}", std::process::id()));
        let path = dir.join("clipboard.bin");
        let mut history = ClipboardHistory::default();
        history.push_text("비밀 메모", "2026-12-19 10:00", 100);
        history.push_text("https://example.com", "2026-12-19 10:01", 101);
        history.push_files(&[r"C:\temp\a.txt".to_string()], "2026-12-19 10:02", 102);
        history.push_image(sample_image(), "2026-12-19 10:03", 103);
        let id = history.items[1].id;
        history.toggle_pin(id);
        save_to(&path, &history).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        assert!(bytes.starts_with(FILE_MAGIC));
        assert!(
            !bytes
                .windows("비밀 메모".len())
                .any(|w| w == "비밀 메모".as_bytes())
        );
        assert_eq!(load_from(&path).unwrap(), history);

        assert!(load_from(&dir.join("missing.bin")).is_err());
        std::fs::write(&path, b"not a clipboard file").unwrap();
        assert!(load_from(&path).is_err());
        std::fs::write(&path, [FILE_MAGIC, b"broken cipher"].concat()).unwrap();
        assert!(load_from(&path).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_to_rejects_oversized_plaintext() {
        let dir =
            std::env::temp_dir().join(format!("dalbear-clipboard-big-{}", std::process::id()));
        let path = dir.join("clipboard.bin");
        let mut history = ClipboardHistory::default();
        for i in 0..180 {
            history.push_text(&format!("{i}-{}", "x".repeat(MAX_ITEM_CHARS)), "t", i);
        }
        assert!(serde_json::to_vec(&history).unwrap().len() > MAX_PLAINTEXT_BYTES);
        assert!(save_to(&path, &history).is_err());
        for item in history.items.iter_mut() {
            item.pinned = true;
        }
        assert!(save_to(&path, &history).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn display_time_handles_short_time_strings() {
        let mut item = sample_text("x", 1);
        item.time = "t".to_string();
        let now = 10 * DAY_SECS;
        assert_eq!(display_time(&item, now), "t");
        item.created_at = now - 5;
        assert_eq!(display_time(&item, now), "방금 전");
    }
}
