use std::fs;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use givre::{Options, export};

#[test]
fn export_maildir_is_readable_offline() {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("givre-src-{stamp}"));
    let output = std::env::temp_dir().join(format!("givre-out-{stamp}"));
    let _ = fs::remove_dir_all(&root);
    let _ = fs::remove_dir_all(&output);
    write_fixture(&root);

    let summary = export(&Options {
        maildir: root.clone(),
        output: output.clone(),
        page_size: 0,
        force: false,
        name: Some("Courrier".to_string()),
        keep_unread: true,
        no_source: false,
    })
    .unwrap();

    assert_eq!(summary.folders, 2);
    assert_eq!(summary.messages, 3);
    assert_eq!(summary.attachments, 2);
    assert_eq!(summary.skipped, 1);

    let tree = fs::read_to_string(output.join("data/tree.js")).unwrap();
    assert!(tree.contains("Inbox"), "{tree}");
    assert!(tree.contains("Senté"), "{tree}");

    let folder = fs::read_to_string(output.join("data/folders/inbox.js")).unwrap();
    let items = parse_items(&folder);
    assert_eq!(items.len(), 2);
    assert_eq!(items[0]["subject"], "Newer with html");
    assert_eq!(items[1]["subject"], "Older plain");
    assert_eq!(items[0]["unread"], true);
    assert_eq!(items[0]["flag"], true);
    assert_eq!(items[0]["att"], true);
    assert_eq!(items[1]["unread"], false);

    let newer_id = items[0]["id"].as_str().unwrap();
    assert!(is_uuid(newer_id), "{newer_id}");
    let view = fs::read_to_string(message_file(&output, "inbox", newer_id, "view.html")).unwrap();
    assert!(!view.contains("alert(\"xss\")"), "{view}");
    assert!(!view.contains("evil.example"), "{view}");
    assert!(view.contains("mailto:ada@example.com"), "{view}");
    assert!(view.contains("data-i18n=\"replyTo\""), "{view}");
    assert!(view.contains("mailto:reply@example.com"), "{view}");
    assert!(view.contains("https://example.com/a"), "{view}");
    assert!(view.contains("target=\"_blank\""), "{view}");
    assert!(
        view.contains("../../../../../../../../assets/message.css"),
        "{view}"
    );
    assert!(view.contains("TestMailer"), "{view}");
    assert!(view.contains("a/") && view.contains("logo.png"), "{view}");
    assert!(
        view.contains("color:red") || view.contains("color: red"),
        "{view}"
    );

    let attach_dir = message_file(&output, "inbox", newer_id, "a");
    let note = fs::read_dir(&attach_dir)
        .unwrap()
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .find(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.ends_with("note.txt"))
        })
        .expect("note attachment");
    assert_eq!(fs::read_to_string(note).unwrap().trim(), "hello attachment");

    let older_id = items[1]["id"].as_str().unwrap();
    assert!(is_uuid(older_id), "{older_id}");
    let older = fs::read_to_string(message_file(&output, "inbox", older_id, "view.html")).unwrap();
    assert!(older.contains("mailto:zoe@example.com"), "{older}");
    assert!(older.contains("https://example.com/old"), "{older}");

    let source =
        fs::read_to_string(message_file(&output, "inbox", newer_id, "source.html")).unwrap();
    assert!(source.contains("From:"), "{source}");

    let en = fs::read_to_string(output.join("assets/lang/en.js")).unwrap();
    let fr = fs::read_to_string(output.join("assets/lang/fr.js")).unwrap();
    assert!(en.contains("INBOX"), "{en}");
    assert!(en.contains("Filter folders"), "{en}");
    assert!(fr.contains("Boîte de réception"), "{fr}");
    assert!(fr.contains("Filtrer les dossiers"), "{fr}");
    let index = fs::read_to_string(output.join("index.html")).unwrap();
    assert!(index.contains("assets/lang/en.js"), "{index}");
    assert!(index.contains("assets/lang/fr.js"), "{index}");
    assert!(view.contains("assets/lang/en.js"), "{view}");
    assert!(view.contains("assets/lang/fr.js"), "{view}");
    assert!(index.contains("assets/lang/zh.js"), "{index}");
    assert!(view.contains("assets/lang/zh.js"), "{view}");
    let zh = fs::read_to_string(output.join("assets/lang/zh.js")).unwrap();
    assert!(zh.contains("收件箱"), "{zh}");
    assert!(index.contains("assets/lang/sv.js"), "{index}");
    assert!(view.contains("assets/lang/sv.js"), "{view}");
    let sv = fs::read_to_string(output.join("assets/lang/sv.js")).unwrap();
    assert!(sv.contains("Inkorg"), "{sv}");
    assert!(index.contains("assets/lang/ja.js"), "{index}");
    assert!(view.contains("assets/lang/ja.js"), "{view}");
    assert!(index.contains("日本語"), "{index}");
    let ja = fs::read_to_string(output.join("assets/lang/ja.js")).unwrap();
    assert!(ja.contains("受信トレイ"), "{ja}");
    let html_tag = index
        .lines()
        .find(|line| line.starts_with("<html"))
        .unwrap();
    assert!(html_tag.contains("lang=\"en\""), "{html_tag}");
    assert!(!html_tag.contains("data-lang"), "{html_tag}");
    assert!(index.contains("Courrier"), "{index}");
    assert!(index.contains("data-part=\"source\""), "{index}");

    let read_out = std::env::temp_dir().join(format!("givre-read-{stamp}"));
    let _ = fs::remove_dir_all(&read_out);
    export(&Options {
        maildir: root.clone(),
        output: read_out.clone(),
        page_size: 0,
        force: false,
        name: None,
        keep_unread: false,
        no_source: true,
    })
    .unwrap();
    let read_index = fs::read_to_string(read_out.join("index.html")).unwrap();
    assert!(!read_index.contains("data-part=\"source\""), "{read_index}");
    assert!(!message_file(&read_out, "inbox", newer_id, "source.html").exists());
    let read_items =
        parse_items(&fs::read_to_string(read_out.join("data/folders/inbox.js")).unwrap());
    assert!(read_items.iter().all(|item| item["unread"] == false));
    let read_tree = parse_items(&fs::read_to_string(read_out.join("data/tree.js")).unwrap());
    assert!(read_tree.iter().all(|node| node["unread"] == 0));

    let _ = fs::remove_dir_all(&root);
    let _ = fs::remove_dir_all(&output);
    let _ = fs::remove_dir_all(&read_out);
}

fn is_uuid(id: &str) -> bool {
    let mut parts = id.split('-');
    let widths = [8, 4, 4, 4, 12];
    let shaped = widths.into_iter().all(|width| {
        parts.next().is_some_and(|part| {
            part.len() == width && part.chars().all(|ch| ch.is_ascii_hexdigit())
        })
    }) && parts.next().is_none();
    shaped && id.as_bytes().get(14) == Some(&b'5')
}

fn message_file(output: &Path, folder: &str, id: &str, name: &str) -> std::path::PathBuf {
    let mut dir = output.join("m").join(folder);
    let mut chars = id.chars();
    for _ in 0..5 {
        dir.push(chars.next().unwrap_or('_').to_string());
    }
    dir.join(id).join(name)
}

fn parse_items(js: &str) -> Vec<serde_json::Value> {
    let start = js.find('[').unwrap();
    let end = js.rfind(']').unwrap();
    serde_json::from_str(&js[start..=end]).unwrap()
}

fn write_fixture(root: &Path) {
    fs::create_dir_all(root.join("cur")).unwrap();
    fs::create_dir_all(root.join(".Sent&AOk-/cur")).unwrap();
    fs::write(root.join("cur/empty"), b"").unwrap();
    fs::write(
        root.join("cur/1700000000.older:2,S"),
        b"From: Zoe <zoe@example.com>\r\n\
To: Bob <bob@example.com>\r\n\
Subject: Older plain\r\n\
Date: Mon, 01 Jan 2024 08:00:00 +0000\r\n\
Message-ID: <older@example.com>\r\n\
MIME-Version: 1.0\r\n\
Content-Type: text/plain; charset=utf-8\r\n\
\r\n\
See https://example.com/old. and zoe@example.com\r\n",
    )
    .unwrap();

    let png = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";
    let newer = format!(
        "From: Ada Lovelace <ada@example.com>\r\n\
Reply-To: Ada Lovelace <reply@example.com>\r\n\
To: Bob <bob@example.com>\r\n\
Cc: Cee <cee@example.com>\r\n\
Subject: Newer with html\r\n\
Date: Tue, 02 Dec 2025 10:00:00 +0000\r\n\
Message-ID: <newer@example.com>\r\n\
X-Mailer: TestMailer\r\n\
Authentication-Results: example.com; dkim=pass\r\n\
MIME-Version: 1.0\r\n\
Content-Type: multipart/mixed; boundary=\"mix\"\r\n\
\r\n\
--mix\r\n\
Content-Type: multipart/alternative; boundary=\"alt\"\r\n\
\r\n\
--alt\r\n\
Content-Type: text/plain; charset=\"utf-8\"\r\n\
\r\n\
Hello https://example.com/a and ada@example.com\r\n\
--alt\r\n\
Content-Type: text/html; charset=\"utf-8\"\r\n\
\r\n\
<html><body><p>Hello <a href=\"https://example.com/a\">link</a></p>\
<img src=\"cid:logo@example.com\"><img src=\"https://evil.example/pixel.png\">\
<script>alert(\"xss\")</script>\
<div style=\"color:red;background:url(https://evil.example/x.png)\">styled</div>\
</body></html>\r\n\
--alt--\r\n\
--mix\r\n\
Content-Type: image/png; name=\"logo.png\"\r\n\
Content-Transfer-Encoding: base64\r\n\
Content-ID: <logo@example.com>\r\n\
Content-Disposition: inline; filename=\"logo.png\"\r\n\
\r\n\
{png}\r\n\
--mix\r\n\
Content-Type: text/plain; name=\"note.txt\"\r\n\
Content-Disposition: attachment; filename=\"note.txt\"\r\n\
\r\n\
hello attachment\r\n\
--mix--\r\n"
    );
    fs::write(root.join("cur/1733000000.newer:2,F"), newer).unwrap();
    fs::write(
        root.join(".Sent&AOk-/cur/1733100000.sent:2,S"),
        b"From: Ada <ada@example.com>\r\n\
To: Bob <bob@example.com>\r\n\
Subject: Archived\r\n\
Date: Wed, 03 Dec 2025 09:00:00 +0000\r\n\
\r\n\
Filed.\r\n",
    )
    .unwrap();
}
