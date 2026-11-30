//! Where a reader is in a scrolling log, so a reflow can put them back (the Lead log).

/// How close to the end (in CSS px) still counts as reading the newest message: a reflow can
/// leave the position a few pixels short of the end.
pub const PINNED_SLACK: f64 = 24.0;

/// Whether a log scrolled to `top` of `height`, showing `client`, is at its newest message.
pub fn at_end(top: f64, height: f64, client: f64) -> bool {
    height - top - client <= PINNED_SLACK
}

#[cfg(test)]
mod tests {
    use super::at_end;

    #[test]
    fn the_end_of_the_log_has_a_little_slack() {
        assert!(at_end(600.0, 1000.0, 400.0), "exactly at the end");
        assert!(at_end(580.0, 1000.0, 400.0), "a hair above, after a reflow");
        assert!(!at_end(500.0, 1000.0, 400.0), "scrolled back to read");
        assert!(at_end(0.0, 300.0, 400.0), "shorter than the box");
    }
}
