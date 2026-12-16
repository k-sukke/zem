//! Numbered progress steps on stderr (`[2/5] Title` … `✓ detail (1.2s)`).

use std::time::Instant;

use console::style;

pub struct Steps {
    total: usize,
    current: usize,
    title: String,
    started: Instant,
}

impl Steps {
    pub fn new(total: usize) -> Self {
        Steps {
            total,
            current: 0,
            title: String::new(),
            started: Instant::now(),
        }
    }

    /// Whether any step has begun (so a failure has a step to report).
    pub fn started(&self) -> bool {
        self.current > 0
    }

    pub fn begin(&mut self, title: &str) {
        self.current += 1;
        self.title = title.to_string();
        self.started = Instant::now();
        eprintln!(
            "{} {title}",
            style(format!("[{}/{}]", self.current, self.total)).dim()
        );
    }

    /// One line of a step that reports several (a board each); `done` ends the step.
    pub fn item(&self, detail: impl AsRef<str>) {
        eprintln!("      {} {}", style("✓").green(), detail.as_ref());
    }

    pub fn done(&self, detail: impl AsRef<str>) {
        eprintln!(
            "      {} {} {}",
            style("✓").green(),
            detail.as_ref(),
            style(format!("({:.1}s)", self.started.elapsed().as_secs_f64())).dim()
        );
    }

    pub fn warn(&self, message: impl AsRef<str>) {
        eprintln!(
            "      {} {}",
            style("warning:").yellow().bold(),
            message.as_ref()
        );
    }

    pub fn fail(&self) {
        eprintln!(
            "      {} {} failed {}\n",
            style("✗").red().bold(),
            style(&self.title).red(),
            style(format!(
                "(step {}/{}, {:.1}s)",
                self.current,
                self.total,
                self.started.elapsed().as_secs_f64()
            ))
            .dim()
        );
    }
}
