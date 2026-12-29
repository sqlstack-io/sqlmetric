//! Usage errors as `sqlmetric` prints them.

use clap::CommandFactory;
use clap::error::{ContextKind, ContextValue};

use crate::cli::models::Cli;

/// `error` without a typo tip that names a hidden flag, so a near miss does not reveal it.
pub(crate) fn without_hidden_tips(mut error: clap::Error) -> clap::Error {
    let hidden: Vec<String> = Cli::command()
        .get_subcommands()
        .flat_map(clap::Command::get_arguments)
        .filter(|argument| argument.is_hide_set())
        .filter_map(clap::Arg::get_long)
        .map(|long| format!("--{long}"))
        .collect();
    let names = |tip: &str| {
        hidden
            .iter()
            .any(|flag| tip.contains(&format!("{flag}'")) || tip == flag)
    };
    if matches!(error.get(ContextKind::SuggestedArg), Some(ContextValue::String(flag)) if names(flag))
    {
        error.remove(ContextKind::SuggestedArg);
    }
    if let Some(ContextValue::StyledStrs(tips)) = error.remove(ContextKind::Suggested) {
        let kept: Vec<clap::builder::StyledStr> = tips
            .into_iter()
            .filter(|tip| !names(&tip.to_string()))
            .collect();
        if !kept.is_empty() {
            error.insert(ContextKind::Suggested, ContextValue::StyledStrs(kept));
        }
    }
    error
}
