use std::path::PathBuf;
use std::process;

use clap::Parser;
use clap::builder::styling::{AnsiColor, Styles};
use tracing::error;

use givre::{Options, export, log};

const STYLES: Styles = Styles::styled()
    .header(AnsiColor::Green.on_default().bold())
    .usage(AnsiColor::Green.on_default().bold())
    .literal(AnsiColor::Cyan.on_default().bold())
    .placeholder(AnsiColor::Yellow.on_default());

#[derive(Parser)]
#[command(
    name = "givre",
    version,
    about = "Freeze a Maildir into an offline HTML archive",
    styles = STYLES
)]
struct Cli {
    /// Maildir root (the directory that contains cur/ and new/)
    maildir: PathBuf,

    /// Directory to write the HTML archive into
    #[arg(short, long, value_name = "DIR")]
    output: PathBuf,

    /// Name shown next to the givre mark. Defaults to the Maildir directory name.
    #[arg(short, long, value_name = "TEXT")]
    name: Option<String>,

    /// Messages per page. 0 virtualizes the whole folder.
    #[arg(short, long, default_value_t = 0, value_name = "N")]
    page_size: usize,

    /// Replace an existing non-empty output directory
    #[arg(short, long)]
    force: bool,

    /// Keep each message's unread state
    #[arg(short = 'K', long)]
    keep_unread: bool,

    /// Skip the raw source of each message
    #[arg(short = 'S', long)]
    no_source: bool,

    /// Increase log verbosity (-v info, -vv debug, -vvv trace)
    #[arg(short, long, action = clap::ArgAction::Count, global = true)]
    verbose: u8,

    /// Suppress all output except errors
    #[arg(short, long, global = true)]
    quiet: bool,
}

fn run() -> anyhow::Result<()> {
    let cli = Cli::parse();
    log::init(cli.verbose, cli.quiet);

    let summary = export(&Options {
        maildir: cli.maildir,
        output: cli.output,
        page_size: cli.page_size,
        force: cli.force,
        name: cli.name,
        keep_unread: cli.keep_unread,
        no_source: cli.no_source,
    })?;

    if !cli.quiet {
        print_summary(&summary);
    }
    Ok(())
}

fn print_summary(summary: &givre::Summary) {
    println!(
        "{}",
        log_line(&format!(
            "[ok]{}[/] folders, [ok]{}[/] messages, [ok]{}[/] attachments",
            summary.folders, summary.messages, summary.attachments
        ))
    );
    if summary.skipped > 0 {
        println!(
            "{}",
            log_line(&format!("[warn]{}[/] skipped", summary.skipped))
        );
    }
}

fn log_line(markup: &str) -> String {
    givre::log::render_stdout(markup)
}

fn main() {
    if let Err(err) = run() {
        error!("{err:#}");
        process::exit(1);
    }
}
