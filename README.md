# givre

givre freezes a Maildir into a static HTML archive. Open `index.html` in a browser, including from `file://`. There is no server to run, and the Maildir itself is left untouched: flags, unread state, and files stay as they were.

The archive is a three-pane reader. Folders on the left, messages in the middle, the open message on the right. A narrow window stacks those panes.

![The givre reader: folders, the inbox, and an open message](doc/reader.png)

## Build

givre is a Rust 2024 program. The binary is named `givre`. The argument is the Maildir root, the directory that contains `cur/` and `new/`.

```sh
cargo build --release
./target/release/givre -o archive ~/Maildir
./target/release/givre -o archive -K -n Mail ~/Maildir
```

`givre --help` lists every flag. The notes below say what they change.

## Options

- `-o`, `--output DIR` is required. It is the directory the archive is written into.
- `-n`, `--name TEXT` is the name shown next to the givre mark. Without it, givre uses the Maildir directory's own name.
- `-p`, `--page-size N` sets how many messages a folder shows per page. `0`, the default, keeps the whole folder in one list and only draws the rows on screen.
- `-f`, `--force` replaces an output directory that already contains files. Without it, givre refuses to write there.
- `-K`, `--keep-unread` keeps each message's unread state in the archive, and the folder counts follow. Without `-K`, every message is shown as read. Either way, the Maildir is not rewritten.
- `-S`, `--no-source` skips the raw source. `source.html` is not written, and the format menu no longer offers Source. HTML and plain text stay.
- `-v`, `--verbose` prints a trace on stderr. `-v`, `-vv`, and `-vvv` go one line per folder, then per message, then per file written. They replace the progress bar, which is only drawn on a terminal when you do not ask for that trace. `-q`, `--quiet` leaves errors only, and skips the final count.

When the export finishes, stdout is a single count of folders, messages, and attachments. A skipped message adds a warning line. The output path is not printed.

## Reading

Folder names and messages can be filtered. The match ignores case and accents in both directions, so "stephane" finds "Stéphane". The folder field sits above the tree. `/` focuses the message field, the arrow keys move between messages, and Escape clears the filter you are in, then leaves it.

The inbox stays first. Drafts, Sent, Archive, Junk, and Trash come next, at every level, with an icon. A few other names count as the same folders: Spam, Deleted, Sent Items, and so on. The match is the whole name, so a folder called Senté is an ordinary folder. Everything else is alphabetical.

The format menu switches a message between HTML and plain text, and Source when it was exported. Attachments are written beside the message and open from the page, with no server. The theme is automatic, light, or dark. The language menu has twenty-one languages. The first visit follows the browser; the choice is remembered after that.

A message's address does not change when its flags change, or when it moves from `new/` to `cur/`. The address comes from the message's unique name, the part before `:`.
