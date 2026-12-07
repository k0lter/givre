use std::io::IsTerminal;

use gilt::color::ColorSystem;
use gilt::console::Console;
use tracing::level_filters::LevelFilter;
use tracing::{Event, Level, Subscriber};
use tracing_subscriber::fmt::format::{FormatEvent, FormatFields, Writer};
use tracing_subscriber::fmt::{self, FmtContext};
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::registry::LookupSpan;
use tracing_subscriber::util::SubscriberInitExt;

/// Gilt has no named theme tags yet, so semantic names are expanded first.
const SEMANTIC_TAGS: &[(&str, &str)] = &[
    ("err", "bold #e5484d"),
    ("ok", "bold #10b981"),
    ("path", "underline #bcbcf5"),
    ("warn", "bold #f76b15"),
];

fn console(color: bool) -> Console {
    Console::builder()
        .force_terminal(color)
        .no_color(!color)
        .color_system_override(ColorSystem::TrueColor)
        .markup(true)
        // The highlighter recolours numbers and would split values like `1.24T`.
        .highlight(false)
        .width(200)
        .build()
}

fn expand_semantic_tags(input: &str) -> String {
    let mut result = input.to_string();
    for (name, style) in SEMANTIC_TAGS {
        result = result.replace(&format!("[{name}]"), &format!("[{style}]"));
        result = result.replace(&format!("[/{name}]"), "[/]");
    }
    result
}

fn render(input: &str, color: bool) -> String {
    let expanded = expand_semantic_tags(input);
    let console = console(color);
    let text = console.render_str(&expanded, None, None, None);
    let segments = text.render();
    console.render_buffer(&segments).trim_end().to_string()
}

pub fn render_markup(input: &str) -> String {
    render(input, true)
}

pub fn render_plain(input: &str) -> String {
    render(input, false)
}

/// Colour on a terminal, plain text when stdout is a pipe.
pub fn render_stdout(input: &str) -> String {
    if std::io::stdout().is_terminal() {
        render_markup(input)
    } else {
        render_plain(input)
    }
}

struct GiltFormatter;

impl<S, N> FormatEvent<S, N> for GiltFormatter
where
    S: Subscriber + for<'a> LookupSpan<'a>,
    N: for<'a> FormatFields<'a> + 'static,
{
    fn format_event(
        &self,
        ctx: &FmtContext<'_, S, N>,
        mut writer: Writer<'_>,
        event: &Event<'_>,
    ) -> std::fmt::Result {
        let level_tag = match *event.metadata().level() {
            Level::ERROR => render_markup("[bold #e5484d]error[/]"),
            Level::WARN => render_markup("[bold #f76b15]warn[/]"),
            Level::INFO => render_markup("[bold #2f81f7]info[/]"),
            Level::DEBUG => render_markup("[bold #8b5cf6]debug[/]"),
            Level::TRACE => render_markup("[dim #64748b]trace[/]"),
        };

        let mut buf = String::new();
        ctx.field_format()
            .format_fields(Writer::new(&mut buf), event)?;
        // A subject or path can contain `[...]`. Gilt would read that as markup.
        writeln!(
            writer,
            "{level_tag} {}",
            render_markup(&gilt::markup::escape(&buf))
        )
    }
}

pub fn init(verbosity: u8, quiet: bool) {
    let filter = if quiet {
        LevelFilter::ERROR
    } else {
        match verbosity {
            0 => LevelFilter::WARN,
            1 => LevelFilter::INFO,
            2 => LevelFilter::DEBUG,
            _ => LevelFilter::TRACE,
        }
    };

    let directive = format!(
        "givre={}",
        match filter {
            LevelFilter::ERROR => "error",
            LevelFilter::WARN => "warn",
            LevelFilter::INFO => "info",
            LevelFilter::DEBUG => "debug",
            LevelFilter::TRACE => "trace",
            LevelFilter::OFF => "off",
        }
    );

    let env_filter = tracing_subscriber::EnvFilter::builder()
        .with_default_directive(LevelFilter::OFF.into())
        .from_env_lossy()
        .add_directive(directive.parse().expect("valid filter directive"));

    tracing_subscriber::registry()
        .with(env_filter)
        // This subscriber writes to stdout unless told otherwise, which would
        // mix the trace into the summary printed there.
        .with(
            fmt::layer()
                .event_format(GiltFormatter)
                .with_ansi(false)
                .with_writer(std::io::stderr),
        )
        .init();
}

/// Live bar only on a terminal and only at the default level, so `-v` logs
/// are not overwritten by the bar.
pub fn progress_enabled() -> bool {
    std::io::stdout().is_terminal()
        && tracing::enabled!(tracing::Level::WARN)
        && !tracing::enabled!(tracing::Level::INFO)
}
