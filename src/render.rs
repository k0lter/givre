use std::borrow::Cow;
use std::cmp::Ordering;
use std::collections::HashMap;
use std::fs;
use std::path::{Component, Path, PathBuf};

use anyhow::{Context, Result, bail};
use mail_parser::{Addr, Address, HeaderValue, Message, MessageParser, MimeHeaders, PartType};
use minijinja::{Environment, Value};
use serde::Serialize;
use tracing::{debug, info, trace, warn};

use crate::maildir::{self, MailFile};
use crate::progress::Bar;

/// Content-Security-Policy on every message page.
/// `script-src 'self'` blocks scripts that survive sanitizing, including
/// inline ones. Chrome still loads this archive's own files from `file://`.
const CSP: &str = "default-src 'none'; img-src 'self' data:; style-src 'self' 'unsafe-inline'; script-src 'self'; base-uri 'none'; form-action 'none'";

/// One directory level per leading character of the message id.
/// Five levels keep a mailbox from holding every message in one directory.
/// Ids are UUID v5, so the prefix is spread across the hex space.
/// Ceiling: one prefix is still one directory. Raise this depth and
/// `ASSET_PREFIX` together if a single bucket outgrows the filesystem.
const SHARD_DEPTH: usize = 5;

/// `../` repeated for `m`, the folder, `SHARD_DEPTH`, and the message id.
const ASSET_PREFIX: &str = "../../../../../../../../";

const EXTRA_HEADERS: &[&str] = &[
    "Authentication-Results",
    "Received-SPF",
    "ARC-Authentication-Results",
    "X-Mailer",
    "User-Agent",
    "X-Originating-IP",
    "List-Id",
];

pub struct Options {
    pub maildir: PathBuf,
    pub output: PathBuf,
    pub page_size: usize,
    pub force: bool,
    /// Replaces the basename shown next to the givre mark.
    pub name: Option<String>,
    /// When set, unread messages stay unread in the archive. The Maildir is left unchanged.
    pub keep_unread: bool,
    /// When set, `source.html` is not written and the format menu has no Source entry.
    pub no_source: bool,
}

pub struct Summary {
    pub folders: usize,
    pub messages: usize,
    pub attachments: usize,
    pub skipped: usize,
}

#[derive(Serialize)]
struct SummaryItem {
    id: String,
    ts: Option<i64>,
    from: String,
    to: String,
    subject: String,
    unread: bool,
    flag: bool,
    att: bool,
}

#[derive(Serialize)]
struct TreeNode {
    id: Option<String>,
    name: String,
    count: usize,
    unread: usize,
    root: bool,
    /// `inbox`, `drafts`, `sent`, `archive`, `junk`, or `trash`.
    /// Absent for an ordinary folder, so the reader does not guess from the name.
    #[serde(skip_serializing_if = "Option::is_none")]
    kind: Option<&'static str>,
    children: Vec<TreeNode>,
}

struct Node {
    segment: String,
    id: Option<String>,
    count: usize,
    unread: usize,
    root: bool,
    children: Vec<Node>,
}

struct Rendered {
    item: SummaryItem,
    attachments: usize,
}

enum MsgError {
    Skip(String),
    Fatal(anyhow::Error),
}

/// Freeze `opts.maildir` into a static archive at `opts.output`.
///
/// Lists are `.js` files executed with a script tag. Browsers block `fetch`
/// on `file://`, which is how the archive is opened.
pub fn export(opts: &Options) -> Result<Summary> {
    info!(
        "freezing {} into {}",
        opts.maildir.display(),
        opts.output.display()
    );
    let mailboxes = maildir::discover(&opts.maildir)?;
    prepare_output(&opts.maildir, &opts.output, opts.force)?;
    write_assets(&opts.output)?;

    let env = templates()?;
    let total: usize = mailboxes.iter().map(|box_| box_.files.len()).sum();
    info!("{} folders, {} messages", mailboxes.len(), total);
    let mut bar = Bar::new("freezing", total);
    let sanitizer = sanitizer();

    let mut messages = 0;
    let mut attachments = 0;
    let mut skipped = 0;
    let mut roots = Vec::new();

    // Summaries live only for the mailbox being written, then the vec is dropped.
    for mailbox in &mailboxes {
        let name = mailbox.segments.join(" / ");
        bar.set_message(&name);
        debug!("folder {name} id {}", mailbox.id);
        let mut items = Vec::new();
        let mut unread = 0;
        for file in &mailbox.files {
            match render_message(
                &opts.output,
                &mailbox.id,
                file,
                &sanitizer,
                &env,
                opts.keep_unread,
                opts.no_source,
            ) {
                Ok(rendered) => {
                    if rendered.item.unread {
                        unread += 1;
                    }
                    attachments += rendered.attachments;
                    messages += 1;
                    debug!(
                        "message {} {} from {} attachments {}",
                        rendered.item.id,
                        rendered.item.subject,
                        rendered.item.from,
                        rendered.attachments
                    );
                    items.push(rendered.item);
                }
                Err(MsgError::Skip(reason)) => {
                    skipped += 1;
                    warn!("skipped {}: {reason}", file.path.display());
                }
                Err(MsgError::Fatal(err)) => return Err(err),
            }
            bar.inc();
        }
        items.sort_by(newest_first);
        write_folder_js(&opts.output, &mailbox.id, &items)?;
        info!("{name}: {} messages", items.len());
        insert_mailbox(
            &mut roots,
            &mailbox.segments,
            mailbox.id.clone(),
            items.len(),
            unread,
            mailbox.is_root,
        );
    }
    bar.finish();

    rollup(&mut roots);
    sort_nodes(&mut roots);
    let tree: Vec<TreeNode> = roots.iter().map(TreeNode::from_node).collect();
    write_tree_js(&opts.output, &tree)?;
    write_index(
        &opts.output,
        &opts.maildir,
        opts.page_size,
        opts.name.as_deref(),
        !opts.no_source,
        &env,
    )?;

    Ok(Summary {
        folders: mailboxes.len(),
        messages,
        attachments,
        skipped,
    })
}

fn message_dir(output: &Path, folder_id: &str, id: &str) -> PathBuf {
    let mut dir = output.join("m").join(folder_id);
    let mut chars = id.chars();
    for _ in 0..SHARD_DEPTH {
        dir.push(chars.next().unwrap_or('_').to_string());
    }
    dir.join(id)
}

fn newest_first(a: &SummaryItem, b: &SummaryItem) -> Ordering {
    match (a.ts, b.ts) {
        (Some(a_ts), Some(b_ts)) => b_ts.cmp(&a_ts).then(a.id.cmp(&b.id)),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => a.id.cmp(&b.id),
    }
}

fn render_message(
    output: &Path,
    folder_id: &str,
    file: &MailFile,
    sanitizer: &ammonia::Builder,
    env: &Environment<'static>,
    keep_unread: bool,
    no_source: bool,
) -> Result<Rendered, MsgError> {
    let bytes = fs::read(&file.path).map_err(|err| MsgError::Skip(err.to_string()))?;
    let message = MessageParser::default()
        .parse(&bytes)
        .ok_or_else(|| MsgError::Skip("not a mail message".to_string()))?;

    let dir = message_dir(output, folder_id, &file.id);
    fs::create_dir_all(&dir).map_err(|err| MsgError::Fatal(err.into()))?;

    let saved = write_attachments(&dir, &message)?;
    let cid_map = cid_map(&saved);
    let html = message_html(&message, &saved, &cid_map, sanitizer, env)?;
    let view = dir.join("view.html");
    fs::write(&view, html).map_err(|err| MsgError::Fatal(err.into()))?;
    trace!("view {}", view.display());
    if !no_source {
        let source = source_html(&message, env)?;
        let source_path = dir.join("source.html");
        fs::write(&source_path, source).map_err(|err| MsgError::Fatal(err.into()))?;
        trace!("source {}", source_path.display());
    }

    let subject = message.subject().unwrap_or("").trim().to_string();
    let from = message
        .from()
        .map(addr_plain)
        .filter(|value| !value.is_empty())
        .unwrap_or_default();
    let to = message
        .to()
        .map(addr_plain)
        .filter(|value| !value.is_empty())
        .unwrap_or_default();
    let ts = message
        .date()
        .filter(|date| date.is_valid())
        .map(|date| date.to_timestamp());

    Ok(Rendered {
        item: SummaryItem {
            id: file.id.clone(),
            ts,
            from,
            to,
            subject,
            unread: file.unread && keep_unread,
            flag: file.flagged,
            att: !saved.is_empty(),
        },
        attachments: saved.len(),
    })
}

struct Saved {
    href: String,
    name: String,
    len: u64,
    cid: Option<String>,
}

fn write_attachments(dir: &Path, message: &Message) -> Result<Vec<Saved>, MsgError> {
    let mut saved = Vec::new();
    for (index, part) in message.attachments().enumerate() {
        if matches!(part.body, PartType::Multipart(_)) {
            continue;
        }
        let name = part
            .attachment_name()
            .map(safe_filename)
            .filter(|name| name != "file")
            .unwrap_or_else(|| fallback_name(part));
        let file_name = format!("{:02}-{name}", index + 1);
        let href = format!("a/{file_name}");
        let path = dir.join("a").join(&file_name);
        if saved.is_empty() {
            fs::create_dir_all(dir.join("a")).map_err(|err| MsgError::Fatal(err.into()))?;
        }
        let bytes = part.contents();
        fs::write(&path, bytes).map_err(|err| MsgError::Fatal(err.into()))?;
        trace!("attachment {} ({} bytes)", path.display(), bytes.len());
        saved.push(Saved {
            href,
            name,
            len: bytes.len() as u64,
            cid: part.content_id().map(normalize_cid),
        });
    }
    Ok(saved)
}

fn cid_map(saved: &[Saved]) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for file in saved {
        if let Some(cid) = &file.cid
            && !cid.is_empty()
        {
            map.insert(cid.clone(), file.href.clone());
        }
    }
    map
}

/// `.html.j2` is escaped by MiniJinja. HTML already produced here (sanitized
/// body, linkified text, `mailto:` links) is passed as a safe string.
fn templates() -> Result<Environment<'static>> {
    let mut env = Environment::new();
    env.add_template("index.html.j2", include_str!("assets/index.html.j2"))?;
    env.add_template("page.html.j2", include_str!("assets/page.html.j2"))?;
    env.add_template("mail.html.j2", include_str!("assets/mail.html.j2"))?;
    Ok(env)
}

fn render(env: &Environment<'static>, name: &str, ctx: Value) -> Result<String> {
    Ok(env.get_template(name)?.render(ctx)?)
}

fn message_html(
    message: &Message,
    saved: &[Saved],
    cid_map: &HashMap<String, String>,
    sanitizer: &ammonia::Builder,
    env: &Environment<'static>,
) -> Result<String, MsgError> {
    let text_raw = message.body_text(0).unwrap_or(Cow::Borrowed(""));
    let text_raw = text_raw.as_ref();
    let html = message.body_html(0).map(|html| {
        let rewritten = rewrite_cids(html.as_ref(), cid_map);
        Value::from_safe_string(blank_targets(&sanitizer.clean(&rewritten).to_string()))
    });
    let text = if text_raw.is_empty() {
        None
    } else {
        Some(Value::from_safe_string(linkify(text_raw)))
    };

    let subject = message.subject().unwrap_or("").trim();
    let from_html = message
        .from()
        .map(addr_html)
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "<span data-i18n=\"unknown\">(unknown)</span>".to_string());

    let mut rows = vec![header(
        Some("from"),
        "From",
        Value::from_safe_string(from_html),
    )];
    if let Some(html) = message
        .reply_to()
        .map(addr_html)
        .filter(|value| !value.is_empty())
    {
        rows.push(header(
            Some("replyTo"),
            "Reply-To",
            Value::from_safe_string(html),
        ));
    }
    if let Some(html) = message
        .to()
        .map(addr_html)
        .filter(|value| !value.is_empty())
    {
        rows.push(header(Some("to"), "To", Value::from_safe_string(html)));
    }
    if let Some(html) = message
        .cc()
        .map(addr_html)
        .filter(|value| !value.is_empty())
    {
        rows.push(header(Some("cc"), "Cc", Value::from_safe_string(html)));
    }
    if let Some(html) = message
        .bcc()
        .map(addr_html)
        .filter(|value| !value.is_empty())
    {
        rows.push(header(Some("bcc"), "Bcc", Value::from_safe_string(html)));
    }
    if let Some(date) = message.date().filter(|date| date.is_valid()) {
        rows.push(header_time(&date.to_rfc3339()));
    }

    let mut extra = Vec::new();
    if let Some(id) = message.message_id() {
        extra.push(header(None, "Message-ID", Value::from(format!("<{id}>"))));
    }
    for name in EXTRA_HEADERS {
        let values = header_texts(message, name);
        if values.is_empty() {
            continue;
        }
        let html = values
            .iter()
            .map(|value| linkify(value))
            .collect::<Vec<_>>()
            .join("<br>");
        extra.push(header(None, name, Value::from_safe_string(html)));
    }

    let attachments: Vec<Value> = saved
        .iter()
        .map(|file| {
            let file_name = file.href.strip_prefix("a/").unwrap_or(&file.href);
            Value::from_pairs([
                ("file", Value::from(file_name)),
                ("name", Value::from(file.name.as_str())),
                ("size", Value::from(format_size(file.len))),
            ])
        })
        .collect();

    let mut mail = vec![
        ("subject", Value::from(subject)),
        ("rows", rows.into_iter().collect()),
        ("extra", extra.into_iter().collect()),
        ("attachments", attachments.into_iter().collect()),
    ];
    if let Some(html) = html {
        mail.push(("html", html));
    }
    if let Some(text) = text {
        mail.push(("text", text));
    }

    let title = if subject.is_empty() {
        "(no subject)"
    } else {
        subject
    };
    let body = render(env, "mail.html.j2", Value::from_pairs(mail)).map_err(MsgError::Fatal)?;
    render(env, "page.html.j2", page_context(title, Some(body), None)).map_err(MsgError::Fatal)
}

fn source_html(message: &Message, env: &Environment<'static>) -> Result<String, MsgError> {
    let raw = String::from_utf8_lossy(message.raw_message());
    render(
        env,
        "page.html.j2",
        page_context("Source", None, Some(raw.as_ref())),
    )
    .map_err(MsgError::Fatal)
}

fn page_context(title: &str, body: Option<String>, source: Option<&str>) -> Value {
    // ASSET_PREFIX is only `.` and `/`. MiniJinja escapes `/` to `&#x2f;`,
    // which would break the relative stylesheet URL.
    let mut pairs = vec![
        ("title", Value::from(title)),
        ("csp", Value::from(CSP)),
        ("prefix", Value::from_safe_string(ASSET_PREFIX.to_string())),
    ];
    if let Some(body) = body {
        pairs.push(("body", Value::from_safe_string(body)));
    }
    if let Some(source) = source {
        pairs.push(("source", Value::from(source)));
    }
    Value::from_pairs(pairs)
}

fn header(key: Option<&str>, label: &str, value: Value) -> Value {
    let mut pairs = Vec::new();
    if let Some(key) = key {
        pairs.push(("key", Value::from(key)));
    }
    pairs.push(("label", Value::from(label)));
    pairs.push(("value", value));
    Value::from_pairs(pairs)
}

fn header_time(rfc: &str) -> Value {
    Value::from_pairs([
        ("key", Value::from("date")),
        ("label", Value::from("Date")),
        ("time", Value::from(rfc)),
    ])
}

fn header_texts(message: &Message, name: &str) -> Vec<String> {
    message
        .headers()
        .iter()
        .filter(|header| header.name.as_str().eq_ignore_ascii_case(name))
        .map(|header| header_value_text(&header.value))
        .filter(|text| !text.is_empty())
        .collect()
}

fn header_value_text(value: &HeaderValue) -> String {
    match value {
        HeaderValue::Text(text) => text.trim().to_string(),
        HeaderValue::TextList(list) => list
            .iter()
            .map(|item| item.trim())
            .filter(|item| !item.is_empty())
            .collect::<Vec<_>>()
            .join(", "),
        HeaderValue::Address(address) => addr_plain(address),
        HeaderValue::DateTime(date) => date.to_rfc3339(),
        HeaderValue::ContentType(content_type) => match content_type.c_subtype.as_deref() {
            Some(subtype) if !subtype.is_empty() => {
                format!("{}/{}", content_type.c_type, subtype)
            }
            _ => content_type.c_type.to_string(),
        },
        HeaderValue::Received(_) | HeaderValue::Empty => String::new(),
    }
}

fn addr_plain(address: &Address) -> String {
    let mut parts = Vec::new();
    each_addr(address, &mut |addr| {
        let name = addr.name.as_deref().filter(|value| !value.is_empty());
        let email = addr.address.as_deref().filter(|value| !value.is_empty());
        match (name, email) {
            (Some(name), Some(email)) => parts.push(format!("{name} <{email}>")),
            (None, Some(email)) => parts.push(email.to_string()),
            (Some(name), None) => parts.push(name.to_string()),
            (None, None) => {}
        }
    });
    parts.join(", ")
}

fn addr_html(address: &Address) -> String {
    let mut parts = Vec::new();
    each_addr(address, &mut |addr| {
        let name = addr.name.as_deref().filter(|value| !value.is_empty());
        let email = addr.address.as_deref().filter(|value| !value.is_empty());
        if name.is_none() && email.is_none() {
            return;
        }
        let mut piece = String::new();
        if let Some(name) = name {
            piece.push_str(&escape(name));
            if email.is_some() {
                piece.push(' ');
            }
        }
        if let Some(email) = email {
            piece.push_str("<a href=\"mailto:");
            piece.push_str(&escape(email));
            piece.push_str("\">");
            piece.push_str(&escape(email));
            piece.push_str("</a>");
        }
        parts.push(piece);
    });
    parts.join(", ")
}

fn each_addr<'a>(address: &'a Address<'a>, visit: &mut dyn FnMut(&'a Addr<'a>)) {
    match address {
        Address::List(list) => {
            for addr in list {
                visit(addr);
            }
        }
        Address::Group(groups) => {
            for group in groups {
                for addr in &group.addresses {
                    visit(addr);
                }
            }
        }
    }
}

fn sanitizer() -> ammonia::Builder<'static> {
    let mut builder = ammonia::Builder::default();
    builder
        .add_generic_attributes(["style"])
        .add_tags(["font"])
        .add_tag_attributes("font", ["color", "face", "size"])
        .add_tag_attributes("td", ["bgcolor", "background"])
        .add_tag_attributes("th", ["bgcolor", "background"])
        .add_tag_attributes("table", ["bgcolor", "background"])
        .link_rel(Some("noopener noreferrer"))
        .attribute_filter(|element, attribute, value| {
            if element == "img" && attribute == "src" && is_remote_url(value) {
                return None;
            }
            if element == "img" && attribute == "srcset" && is_remote_srcset(value) {
                return None;
            }
            if attribute == "background" && is_remote_url(value) {
                return None;
            }
            if attribute == "style" {
                let scrubbed = scrub_style(value);
                if scrubbed.trim().is_empty() {
                    return None;
                }
                return Some(Cow::Owned(scrubbed));
            }
            Some(Cow::Borrowed(value))
        });
    builder
}

fn is_remote_url(value: &str) -> bool {
    let lower = value.trim().to_ascii_lowercase();
    lower.starts_with("http:")
        || lower.starts_with("https:")
        || lower.starts_with("//")
        || lower.starts_with("javascript:")
}

fn is_remote_srcset(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    lower.contains("http:") || lower.contains("https:") || lower.contains("//")
}

/// Drops `expression()`, `@import` and remote `url()` from a style attribute.
/// Ceiling: this is a scan, not a CSS parser. A real parser is the upgrade if
/// a bypass shows up. The page CSP still blocks foreign scripts and images.
fn scrub_style(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while i < bytes.len() {
        if starts_with_ci(input, i, "expression")
            && followed_by_paren(input, i + "expression".len())
        {
            let paren = skip_ws_bytes(input, i + "expression".len());
            i = floor_boundary(input, skip_balanced(input, paren));
            continue;
        }
        if starts_with_ci(input, i, "@import") {
            i += "@import".len();
            while i < bytes.len() && bytes[i] != b';' {
                i += 1;
            }
            if i < bytes.len() {
                i += 1;
            }
            i = floor_boundary(input, i);
            continue;
        }
        if starts_with_ci(input, i, "url(") {
            let start = i;
            let end = skip_balanced(input, i + 3);
            let inner_end = end.saturating_sub(1);
            let inner = if inner_end > i + 4 {
                &input[i + 4..floor_boundary(input, inner_end).max(i + 4)]
            } else {
                ""
            };
            if url_fn_is_remote(inner) {
                i = floor_boundary(input, end);
                continue;
            }
            let end = floor_boundary(input, end);
            out.push_str(&input[start..end]);
            i = end;
            continue;
        }
        let ch = input[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn url_fn_is_remote(content: &str) -> bool {
    let trimmed = content
        .trim()
        .trim_matches(|ch| ch == '"' || ch == '\'' || ch == ' ');
    is_remote_url(trimmed)
}

fn followed_by_paren(input: &str, i: usize) -> bool {
    input
        .get(i..)
        .is_some_and(|rest| rest.trim_start().starts_with('('))
}

fn skip_ws_bytes(input: &str, mut i: usize) -> usize {
    let bytes = input.as_bytes();
    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    i
}

fn skip_balanced(input: &str, mut i: usize) -> usize {
    let bytes = input.as_bytes();
    if i >= bytes.len() || bytes[i] != b'(' {
        return i;
    }
    let mut depth = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                i += 1;
                if depth == 0 {
                    return i;
                }
                continue;
            }
            _ => {}
        }
        i += 1;
    }
    i
}

fn floor_boundary(input: &str, index: usize) -> usize {
    input.floor_char_boundary(index.min(input.len()))
}

fn starts_with_ci(input: &str, i: usize, pattern: &str) -> bool {
    let Some(rest) = input.get(i..) else {
        return false;
    };
    rest.len() >= pattern.len()
        && rest.as_bytes()[..pattern.len()].eq_ignore_ascii_case(pattern.as_bytes())
}

fn rewrite_cids(html: &str, map: &HashMap<String, String>) -> String {
    let mut out = String::with_capacity(html.len());
    let bytes = html.as_bytes();
    let mut i = 0;
    while i < html.len() {
        if starts_with_ci(html, i, "cid:") {
            let start = i + 4;
            let mut end = start;
            while end < bytes.len()
                && !matches!(
                    bytes[end],
                    b'"' | b'\'' | b' ' | b'>' | b')' | b'\n' | b'\r' | b'\t'
                )
            {
                end += 1;
            }
            end = floor_boundary(html, end);
            if let Some(path) = map.get(&normalize_cid(&html[start..end])) {
                out.push_str(path);
                i = end;
                continue;
            }
        }
        let ch = html[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn normalize_cid(raw: &str) -> String {
    let trimmed = raw.trim().trim_matches(|ch| ch == '<' || ch == '>');
    percent_decode(trimmed).to_ascii_lowercase()
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(high), Some(low)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2]))
        {
            out.push((high << 4) | low);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn blank_targets(html: &str) -> String {
    let mut out = String::with_capacity(html.len() + 32);
    let mut rest = html;
    while let Some(pos) = rest.find("<a") {
        out.push_str(&rest[..pos]);
        let after = &rest[pos + 2..];
        if after.starts_with([' ', '\n', '\t', '\r', '>']) {
            out.push_str("<a target=\"_blank\"");
        } else {
            out.push_str("<a");
        }
        rest = after;
    }
    out.push_str(rest);
    out
}

fn linkify(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < text.len() {
        if is_boundary(text, i) {
            if let Some(len) = match_url(&text[i..]) {
                push_link(&mut out, &text[i..i + len]);
                i += len;
                continue;
            }
            if let Some(len) = match_email(&text[i..]) {
                let email = &text[i..i + len];
                out.push_str("<a href=\"mailto:");
                push_escaped(&mut out, email);
                out.push_str("\">");
                push_escaped(&mut out, email);
                out.push_str("</a>");
                i += len;
                continue;
            }
        }
        let ch = text[i..].chars().next().unwrap();
        push_escaped_char(&mut out, ch);
        i += ch.len_utf8();
    }
    out
}

fn push_link(out: &mut String, url: &str) {
    out.push_str("<a href=\"");
    push_escaped(out, url);
    out.push_str("\" target=\"_blank\" rel=\"noopener noreferrer\">");
    push_escaped(out, url);
    out.push_str("</a>");
}

fn is_boundary(text: &str, index: usize) -> bool {
    if index == 0 {
        return true;
    }
    let prev = text[..index].chars().next_back().unwrap();
    !prev.is_ascii_alphanumeric()
}

fn match_url(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let prefix = if bytes.len() >= 8 && bytes[..8].eq_ignore_ascii_case(b"https://") {
        8
    } else if bytes.len() >= 7 && bytes[..7].eq_ignore_ascii_case(b"http://") {
        7
    } else {
        return None;
    };
    let mut end = prefix;
    while end < bytes.len() && !is_url_stop(bytes[end]) {
        end += 1;
    }
    while end > prefix
        && matches!(
            bytes[end - 1],
            b'.' | b',' | b';' | b':' | b'!' | b'?' | b')' | b']'
        )
    {
        end -= 1;
    }
    if end == prefix {
        None
    } else {
        Some(text.floor_char_boundary(end))
    }
}

fn is_url_stop(byte: u8) -> bool {
    byte.is_ascii_whitespace() || matches!(byte, b'<' | b'>' | b'"' | b'\'')
}

fn match_email(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut i = 0;
    if i >= bytes.len() || !is_email_local(bytes[i]) {
        return None;
    }
    while i < bytes.len() && is_email_local(bytes[i]) {
        i += 1;
    }
    if i >= bytes.len() || bytes[i] != b'@' {
        return None;
    }
    i += 1;
    let domain_start = i;
    let mut saw_dot = false;
    while i < bytes.len() && is_email_domain(bytes[i]) {
        if bytes[i] == b'.' {
            saw_dot = true;
        }
        i += 1;
    }
    while i > domain_start && bytes[i - 1] == b'.' {
        i -= 1;
    }
    if !saw_dot || i == domain_start {
        return None;
    }
    let tld = text[..i].rsplit('.').next().unwrap_or("");
    if tld.len() < 2 || !tld.bytes().all(|byte| byte.is_ascii_alphabetic()) {
        return None;
    }
    Some(i)
}

fn is_email_local(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'%' | b'+' | b'-')
}

fn is_email_domain(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-')
}

fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    push_escaped(&mut out, text);
    out
}

fn push_escaped(out: &mut String, text: &str) {
    for ch in text.chars() {
        push_escaped_char(out, ch);
    }
}

fn push_escaped_char(out: &mut String, ch: char) {
    match ch {
        '&' => out.push_str("&amp;"),
        '<' => out.push_str("&lt;"),
        '>' => out.push_str("&gt;"),
        '"' => out.push_str("&quot;"),
        '\'' => out.push_str("&#39;"),
        _ => out.push(ch),
    }
}

fn safe_filename(name: &str) -> String {
    let name = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let mut out = String::new();
    for ch in name.chars() {
        if ch.is_control() || matches!(ch, '<' | '>' | ':' | '"' | '|' | '?' | '*' | '\0') {
            out.push('_');
        } else {
            out.push(ch);
        }
    }
    let trimmed = out.trim().trim_matches('.').trim().to_string();
    if trimmed.is_empty() {
        "file".to_string()
    } else {
        trimmed
    }
}

fn fallback_name(part: &mail_parser::MessagePart) -> String {
    let subtype = part
        .content_type()
        .and_then(|content_type| content_type.c_subtype.as_deref())
        .unwrap_or("bin")
        .to_ascii_lowercase();
    let ext = match subtype.as_str() {
        "jpeg" => "jpg",
        "plain" => "txt",
        "rfc822" => "eml",
        other if other.len() <= 8 && other.bytes().all(|byte| byte.is_ascii_alphanumeric()) => {
            other
        }
        _ => "bin",
    };
    format!("file.{ext}")
}

fn format_size(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{:.1} MB", bytes as f64 / 1024.0 / 1024.0)
    }
}

fn insert_mailbox(
    nodes: &mut Vec<Node>,
    path: &[String],
    id: String,
    count: usize,
    unread: usize,
    root: bool,
) {
    if path.is_empty() {
        return;
    }
    let pos = if let Some(pos) = nodes.iter().position(|node| node.segment == path[0]) {
        pos
    } else {
        nodes.push(Node {
            segment: path[0].clone(),
            id: None,
            count: 0,
            unread: 0,
            root: false,
            children: Vec::new(),
        });
        nodes.len() - 1
    };
    if path.len() == 1 {
        nodes[pos].id = Some(id);
        nodes[pos].count = count;
        nodes[pos].unread = unread;
        nodes[pos].root = root;
    } else {
        insert_mailbox(
            &mut nodes[pos].children,
            &path[1..],
            id,
            count,
            unread,
            root,
        );
    }
}

/// Synthetic parents show the sum of the mailboxes under them.
/// A real mailbox keeps its own count; the returned pair includes descendants
/// so the parent above can roll those up.
fn rollup(nodes: &mut [Node]) -> (usize, usize) {
    let mut total_count = 0;
    let mut total_unread = 0;
    for node in nodes {
        let (child_count, child_unread) = rollup(&mut node.children);
        if node.id.is_none() {
            node.count = child_count;
            node.unread = child_unread;
            total_count += child_count;
            total_unread += child_unread;
        } else {
            total_count += node.count + child_count;
            total_unread += node.unread + child_unread;
        }
    }
    (total_count, total_unread)
}

/// Mail clients keep these mailboxes above the alphabetical tree.
/// The name is the decoded segment (`Sent`, not `.Sent`). The match is the
/// whole name, so `Senté` stays with the ordinary folders.
fn folder_kind(segment: &str) -> Option<&'static str> {
    match segment.to_lowercase().as_str() {
        "drafts" | "draft" => Some("drafts"),
        "sent" | "sent messages" | "sent items" => Some("sent"),
        "archive" | "archives" => Some("archive"),
        "junk" | "spam" | "junk mail" => Some("junk"),
        "trash" | "deleted" | "deleted items" | "deleted messages" | "bin" => Some("trash"),
        _ => None,
    }
}

/// The root node is the inbox. A nested folder that happens to be named
/// Inbox stays in the alphabetical group.
fn node_kind(node: &Node) -> Option<&'static str> {
    if node.root {
        Some("inbox")
    } else {
        folder_kind(&node.segment)
    }
}

fn folder_rank(node: &Node) -> u8 {
    if node.root {
        return 0;
    }
    match folder_kind(&node.segment) {
        Some("drafts") => 1,
        Some("sent") => 2,
        Some("archive") => 3,
        Some("junk") => 4,
        Some("trash") => 5,
        _ => 6,
    }
}

fn sort_nodes(nodes: &mut [Node]) {
    nodes.sort_by(|a, b| {
        folder_rank(a)
            .cmp(&folder_rank(b))
            .then_with(|| a.segment.to_lowercase().cmp(&b.segment.to_lowercase()))
    });
    for node in nodes {
        sort_nodes(&mut node.children);
    }
}

impl TreeNode {
    fn from_node(node: &Node) -> Self {
        TreeNode {
            id: node.id.clone(),
            name: node.segment.clone(),
            count: node.count,
            unread: node.unread,
            root: node.root,
            kind: node_kind(node),
            children: node.children.iter().map(TreeNode::from_node).collect(),
        }
    }
}

fn write_folder_js(output: &Path, id: &str, items: &[SummaryItem]) -> Result<()> {
    let id_js = serde_json::to_string(id)?;
    let body = serde_json::to_string(items)?;
    let js = js_payload(format!("givreFolder({id_js},{body});\n"));
    let path = output.join("data/folders").join(format!("{id}.js"));
    fs::write(path, js)?;
    Ok(())
}

fn write_tree_js(output: &Path, tree: &[TreeNode]) -> Result<()> {
    let body = serde_json::to_string(tree)?;
    let js = js_payload(format!("givreTree({body});\n"));
    fs::write(output.join("data/tree.js"), js)?;
    Ok(())
}

/// `<` would close a script element if this file is ever inlined.
/// U+2028/U+2029 break JavaScript string literals.
fn js_payload(js: String) -> String {
    js.replace('<', "\\u003c")
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029")
}

fn write_index(
    output: &Path,
    maildir: &Path,
    page_size: usize,
    name: Option<&str>,
    source: bool,
    env: &Environment<'static>,
) -> Result<()> {
    let archive = name.map(str::to_string).unwrap_or_else(|| {
        maildir
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Maildir".to_string())
    });
    let html = render(
        env,
        "index.html.j2",
        Value::from_pairs([
            ("page_size", Value::from(page_size)),
            ("archive", Value::from(archive)),
            ("source", Value::from(source)),
        ]),
    )?;
    fs::write(output.join("index.html"), html)?;
    Ok(())
}

fn write_assets(output: &Path) -> Result<()> {
    let dir = output.join("assets");
    let lang = dir.join("lang");
    fs::create_dir_all(&lang)?;
    fs::write(dir.join("app.css"), include_str!("assets/app.css"))?;
    fs::write(dir.join("app.js"), include_str!("assets/app.js"))?;
    fs::write(dir.join("message.css"), include_str!("assets/message.css"))?;
    fs::write(dir.join("message.js"), include_str!("assets/message.js"))?;
    for (name, source) in [
        ("en.js", include_str!("assets/lang/en.js")),
        ("zh.js", include_str!("assets/lang/zh.js")),
        ("hi.js", include_str!("assets/lang/hi.js")),
        ("es.js", include_str!("assets/lang/es.js")),
        ("fr.js", include_str!("assets/lang/fr.js")),
        ("ar.js", include_str!("assets/lang/ar.js")),
        ("bn.js", include_str!("assets/lang/bn.js")),
        ("pt.js", include_str!("assets/lang/pt.js")),
        ("ru.js", include_str!("assets/lang/ru.js")),
        ("ur.js", include_str!("assets/lang/ur.js")),
        ("id.js", include_str!("assets/lang/id.js")),
        ("de.js", include_str!("assets/lang/de.js")),
        ("cs.js", include_str!("assets/lang/cs.js")),
        ("el.js", include_str!("assets/lang/el.js")),
        ("hu.js", include_str!("assets/lang/hu.js")),
        ("it.js", include_str!("assets/lang/it.js")),
        ("nl.js", include_str!("assets/lang/nl.js")),
        ("pl.js", include_str!("assets/lang/pl.js")),
        ("ro.js", include_str!("assets/lang/ro.js")),
        ("sv.js", include_str!("assets/lang/sv.js")),
        ("ja.js", include_str!("assets/lang/ja.js")),
    ] {
        fs::write(lang.join(name), source)?;
    }
    debug!("wrote assets {}", dir.display());
    Ok(())
}

fn prepare_output(maildir: &Path, output: &Path, force: bool) -> Result<()> {
    let mail = maildir
        .canonicalize()
        .with_context(|| maildir.display().to_string())?;
    let out_resolved = if output.exists() {
        output.canonicalize().unwrap_or_else(|_| normalize(output))
    } else {
        normalize(output)
    };
    if out_resolved == mail || out_resolved.starts_with(&mail) || mail.starts_with(&out_resolved) {
        bail!("output overlaps the Maildir");
    }
    if let Ok(cwd) = std::env::current_dir() {
        let cwd = cwd.canonicalize().unwrap_or(cwd);
        if out_resolved == cwd {
            bail!("refusing to use the current directory as output");
        }
    }
    let mut replaced = false;
    if output.exists() {
        if !output.is_dir() {
            bail!("output exists and is not a directory");
        }
        let empty = fs::read_dir(output)?.next().is_none();
        if !empty && !force {
            bail!("output is not empty; pass --force to replace it");
        }
        if !empty && force {
            fs::remove_dir_all(output)?;
            replaced = true;
        }
    }
    fs::create_dir_all(output.join("assets"))?;
    fs::create_dir_all(output.join("data/folders"))?;
    fs::create_dir_all(output.join("m"))?;
    if replaced {
        debug!("output {} replaced", output.display());
    } else {
        debug!("output {} created", output.display());
    }
    Ok(())
}

fn normalize(path: &Path) -> PathBuf {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(path)
    };
    let mut out = PathBuf::new();
    for component in absolute.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(segment: &str, root: bool) -> Node {
        Node {
            segment: segment.to_string(),
            id: None,
            count: 0,
            unread: 0,
            root,
            children: Vec::new(),
        }
    }

    #[test]
    fn special_folders_sort_after_inbox() {
        let mut nodes = vec![
            node("Senté", false),
            node("Trash", false),
            node("Alpha", false),
            node("Junk", false),
            node("Inbox", true),
            node("Archive", false),
            node("Sent", false),
            node("Drafts", false),
        ];
        sort_nodes(&mut nodes);
        let tree: Vec<_> = nodes.iter().map(TreeNode::from_node).collect();
        let names: Vec<_> = tree.iter().map(|item| item.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "Inbox", "Drafts", "Sent", "Archive", "Junk", "Trash", "Alpha", "Senté"
            ]
        );
        let kinds: Vec<_> = tree.iter().map(|item| item.kind).collect();
        assert_eq!(
            kinds,
            [
                Some("inbox"),
                Some("drafts"),
                Some("sent"),
                Some("archive"),
                Some("junk"),
                Some("trash"),
                None,
                None,
            ]
        );
        assert_eq!(folder_kind("Sent Items"), Some("sent"));
        assert_eq!(folder_kind("SPAM"), Some("junk"));
        assert_eq!(folder_kind("Deleted Items"), Some("trash"));
        assert_eq!(folder_kind("Senté"), None);
    }

    #[test]
    fn scrub_drops_remote_urls_and_keeps_local_ones() {
        let scrubbed =
            scrub_style("color:red;background:url(https://evil.test/a.png);font:url(logo.png)");
        assert!(!scrubbed.to_ascii_lowercase().contains("https:"));
        assert!(scrubbed.contains("logo.png"));
        assert!(scrubbed.contains("color:red"));
        assert!(
            !scrub_style("width:expression(alert(1))")
                .to_ascii_lowercase()
                .contains("expression")
        );
    }

    #[test]
    fn message_dir_splits_the_id_prefix() {
        let dir = message_dir(
            Path::new("out"),
            "inbox",
            "1656949930-m704520p1115372-scruffy-s-10213-w-10431",
        );
        assert_eq!(
            dir,
            Path::new("out/m/inbox/1/6/5/6/9/1656949930-m704520p1115372-scruffy-s-10213-w-10431")
        );
    }

    #[test]
    fn short_message_id_is_padded() {
        let dir = message_dir(Path::new("out"), "inbox", "ab");
        assert_eq!(dir, Path::new("out/m/inbox/a/b/_/_/_/ab"));
    }

    #[test]
    fn linkify_urls_and_mail_addresses() {
        let html = linkify("See https://example.com/old. and zoe@example.com");
        assert!(html.contains("href=\"https://example.com/old\""));
        assert!(html.contains("href=\"mailto:zoe@example.com\""));
        assert!(html.contains(">https://example.com/old</a>."));
    }
}
