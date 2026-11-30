// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

//! Hand-rolled argument parsing.
//!
//! Only two option spellings exist: `--flag value` and `--flag=value`. Flags are
//! never abbreviated, never combined and never single-dash; a token that starts
//! with a dash is a flag, so a positional argument that starts with a dash must
//! be written after `--`.
//!
//! Each subcommand declares its flags up front as a [`FlagSpec`] table, which is
//! what keeps the grammar unambiguous: a boolean flag never consumes the token
//! that follows it, and a value flag consumes the next token even when that
//! token starts with a dash. An unknown flag is rejected while parsing, so no
//! command has to re-check its flag set afterwards — there is no positional
//! ambiguity left to resolve.

use std::fmt;

/// One flag a subcommand accepts, and whether it carries a value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FlagSpec {
    name: &'static str,
    takes_value: bool,
}

impl FlagSpec {
    /// Declares a boolean flag.
    pub(crate) const fn flag(name: &'static str) -> Self {
        Self {
            name,
            takes_value: false,
        }
    }

    /// Declares a flag that requires one value.
    pub(crate) const fn value(name: &'static str) -> Self {
        Self {
            name,
            takes_value: true,
        }
    }

    fn lookup(specs: &[FlagSpec], name: &str) -> Option<Self> {
        specs.iter().copied().find(|spec| spec.name == name)
    }
}

/// A usage error: the arguments could not be interpreted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UsageError {
    message: String,
    usage: &'static str,
}

impl UsageError {
    pub(crate) fn new(message: impl Into<String>, usage: &'static str) -> Self {
        Self {
            message: message.into(),
            usage,
        }
    }

    /// Returns the human-readable reason.
    pub(crate) fn message(&self) -> &str {
        &self.message
    }

    /// Returns the command synopsis printed after `usage: tiangong `.
    pub(crate) fn usage(&self) -> &'static str {
        self.usage
    }
}

impl fmt::Display for UsageError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

/// One `--name` or `--name=value` token, in the order it was written.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Flag {
    name: String,
    value: Option<String>,
}

/// The positional arguments and flags of one subcommand.
#[derive(Debug, Clone)]
pub(crate) struct ParsedArgs {
    positionals: Vec<String>,
    flags: Vec<Flag>,
}

impl ParsedArgs {
    /// Splits the tokens after the subcommand name against `spec`.
    pub(crate) fn parse(
        tokens: &[String],
        command: &str,
        spec: &[FlagSpec],
        usage: &'static str,
    ) -> Result<Self, UsageError> {
        let mut positionals = Vec::new();
        let mut flags = Vec::new();
        let mut index = 0;
        let mut only_positionals = false;
        while let Some(token) = tokens.get(index) {
            index += 1;
            if only_positionals {
                positionals.push(token.clone());
                continue;
            }
            if token == "--" {
                only_positionals = true;
                continue;
            }
            let Some(rest) = token.strip_prefix("--") else {
                if token.starts_with('-') && token != "-" {
                    return Err(UsageError::new(
                        format!(
                            "unknown option `{token}`; options are written `--name value` or `--name=value`"
                        ),
                        usage,
                    ));
                }
                positionals.push(token.clone());
                continue;
            };
            if rest.is_empty() {
                return Err(UsageError::new(
                    "`--` must be followed by a positional argument",
                    usage,
                ));
            }
            let (name, inline) = match rest.split_once('=') {
                Some((name, value)) => (name, Some(value.to_owned())),
                None => (rest, None),
            };
            if name.is_empty() {
                return Err(UsageError::new(
                    format!("`{token}` does not name an option"),
                    usage,
                ));
            }
            let Some(flag_spec) = FlagSpec::lookup(spec, name) else {
                return Err(UsageError::new(
                    format!("unknown flag `--{name}` for `{command}`"),
                    usage,
                ));
            };
            let value = if flag_spec.takes_value {
                match inline {
                    Some(value) => Some(value),
                    None => match tokens.get(index) {
                        Some(next) => {
                            index += 1;
                            Some(next.clone())
                        }
                        None => return Err(UsageError::new(missing_value(name), usage)),
                    },
                }
            } else {
                if inline.is_some() {
                    return Err(UsageError::new(
                        format!("flag `--{name}` does not take a value"),
                        usage,
                    ));
                }
                None
            };
            flags.push(Flag {
                name: name.to_owned(),
                value,
            });
        }
        Ok(Self { positionals, flags })
    }

    /// Returns the positional arguments in order.
    pub(crate) fn positionals(&self) -> &[String] {
        &self.positionals
    }

    /// Requires between `min` and `max` positional arguments.
    pub(crate) fn expect_positionals(
        &self,
        min: usize,
        max: usize,
        usage: &'static str,
    ) -> Result<(), UsageError> {
        let count = self.positionals.len();
        if count < min || count > max {
            let expected = if min == max {
                format!("{min}")
            } else if max == usize::MAX {
                format!("at least {min}")
            } else {
                format!("between {min} and {max}")
            };
            return Err(UsageError::new(
                format!("expected {expected} argument(s), got {count}"),
                usage,
            ));
        }
        Ok(())
    }

    /// Removes and reports one boolean flag.
    pub(crate) fn take_flag(
        &mut self,
        name: &str,
        usage: &'static str,
    ) -> Result<bool, UsageError> {
        let taken = self.take_all(name);
        if taken.len() > 1 {
            return Err(UsageError::new(
                format!("flag `--{name}` was given more than once"),
                usage,
            ));
        }
        Ok(!taken.is_empty())
    }

    /// Removes and reports one flag that requires exactly one value.
    pub(crate) fn take_value(
        &mut self,
        name: &str,
        usage: &'static str,
    ) -> Result<Option<String>, UsageError> {
        let taken = self.take_all(name);
        if taken.len() > 1 {
            return Err(UsageError::new(
                format!("flag `--{name}` was given more than once"),
                usage,
            ));
        }
        match taken.into_iter().next() {
            Some(flag) => match flag.value {
                Some(value) => Ok(Some(value)),
                None => Err(UsageError::new(missing_value(name), usage)),
            },
            None => Ok(None),
        }
    }

    /// Removes and reports one flag that may repeat.
    pub(crate) fn take_values(
        &mut self,
        name: &str,
        usage: &'static str,
    ) -> Result<Vec<String>, UsageError> {
        let taken = self.take_all(name);
        let mut values = Vec::with_capacity(taken.len());
        for flag in taken {
            match flag.value {
                Some(value) => values.push(value),
                None => return Err(UsageError::new(missing_value(name), usage)),
            }
        }
        Ok(values)
    }

    fn take_all(&mut self, name: &str) -> Vec<Flag> {
        let mut taken = Vec::new();
        let mut index = 0;
        while index < self.flags.len() {
            if self.flags[index].name == name {
                taken.push(self.flags.remove(index));
            } else {
                index += 1;
            }
        }
        taken
    }
}

fn missing_value(name: &str) -> String {
    format!("flag `--{name}` requires a value")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tokens(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
    }

    const SPEC: &[FlagSpec] = &[
        FlagSpec::flag("new-docx"),
        FlagSpec::value("find"),
        FlagSpec::value("part"),
    ];

    fn parse(values: &[&str]) -> Result<ParsedArgs, UsageError> {
        ParsedArgs::parse(&tokens(values), "export", SPEC, "export [--new-docx]")
    }

    #[test]
    fn space_and_equals_forms_are_equivalent() {
        let spaced = parse(&["--find", "a", "file.docx"]).expect("parsed");
        let equals = parse(&["--find=a", "file.docx"]).expect("parsed");
        assert_eq!(spaced.flags, equals.flags);
        assert_eq!(spaced.positionals(), ["file.docx"]);
        assert_eq!(equals.positionals(), ["file.docx"]);
    }

    #[test]
    fn boolean_flag_does_not_consume_the_next_token() {
        let mut parsed = parse(&["--new-docx", "in.docx", "out.docx"]).expect("parsed");
        assert_eq!(parsed.positionals(), ["in.docx", "out.docx"]);
        assert!(parsed.take_flag("new-docx", "").expect("boolean"));
    }

    #[test]
    fn single_dash_option_is_rejected() {
        let error = parse(&["-x"]).expect_err("rejected");
        assert!(error.message().contains("unknown option `-x`"));
    }

    #[test]
    fn dash_dash_makes_the_rest_positional() {
        let parsed = parse(&["--", "--file.docx"]).expect("parsed");
        assert_eq!(parsed.positionals(), ["--file.docx"]);
    }

    #[test]
    fn unknown_flag_is_rejected_during_parsing() {
        let error = parse(&["--other", "x"]).expect_err("rejected");
        assert!(
            error
                .message()
                .contains("unknown flag `--other` for `export`")
        );
    }

    #[test]
    fn boolean_flag_with_a_value_is_rejected() {
        let error = parse(&["--new-docx=yes"]).expect_err("rejected");
        assert!(error.message().contains("does not take a value"));
    }

    #[test]
    fn repeated_value_flag_is_rejected_by_take_value() {
        let mut parsed = parse(&["--part", "a", "--part", "b"]).expect("parsed");
        let error = parsed.take_value("part", "").expect_err("rejected");
        assert!(error.message().contains("more than once"));
    }

    #[test]
    fn repeated_part_flag_collects_every_value() {
        let mut parsed = parse(&["--part", "a", "--part=b"]).expect("parsed");
        assert_eq!(
            parsed.take_values("part", "").expect("values"),
            ["a".to_owned(), "b".to_owned()]
        );
    }

    #[test]
    fn missing_value_is_reported() {
        let error = parse(&["--find"]).expect_err("rejected");
        assert!(error.message().contains("requires a value"));
    }

    #[test]
    fn value_that_starts_with_a_dash_is_consumed() {
        let mut parsed = parse(&["--find", "--with", "a.docx"]).expect("parsed");
        assert_eq!(
            parsed.take_value("find", "").expect("value").as_deref(),
            Some("--with")
        );
        assert!(parsed.take_value("with", "").expect("absent").is_none());
    }
}
