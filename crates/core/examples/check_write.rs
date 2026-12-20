//! The release write check: `just check-write` writes one draft review thread on the permanent fixture PR
//! #1173, reads it back in the user's Pending review, then deletes it. It runs with the user's token, by
//! hand, not on CI.

#![expect(
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    reason = "a developer's command line: a failure should stop it and say why in the terminal"
)]

use tsugiki_core::github::GitHub;
use tsugiki_core::token::{TokenFrom, read_token};
use tsugiki_core::write_check::{FIXTURE_URL, check_write};
use tsugiki_token::Https;

fn main() {
    let token = read_token(TokenFrom::LIVE).expect("read the token");
    let github = GitHub::new(Box::new(Https::new()), token);
    if let Err(problem) = check_write(&github) {
        panic!("Write check failed: {}", problem.message);
    }
    println!("Write check passed: {FIXTURE_URL} has no Pending review.");
}
