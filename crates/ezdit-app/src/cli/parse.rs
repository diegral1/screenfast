use std::collections::{HashMap, HashSet};
pub(crate) const BOOL_FLAGS: &[&str] = &[
    "json",
    "yes",
    "no-place",
    "captions-srt",
    "help",
    "audio",
    "video",
    "place",
];
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum CliError {
    Usage(String),
    Error(String),
}
impl CliError {
    pub(crate) fn exit_code(&self) -> i32 {
        match self {
            Self::Usage(_) => 2,
            Self::Error(_) => 1,
        }
    }
    pub(crate) fn code(&self) -> &'static str {
        match self {
            Self::Usage(_) => "usage",
            Self::Error(_) => "error",
        }
    }
    pub(crate) fn message(&self) -> &str {
        match self {
            Self::Usage(message) | Self::Error(message) => message,
        }
    }
}
impl std::fmt::Display for CliError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.message())
    }
}
impl std::error::Error for CliError {}
pub(crate) fn usage(message: impl Into<String>) -> CliError {
    CliError::Usage(message.into())
}
pub(crate) fn error(message: impl Into<String>) -> CliError {
    CliError::Error(message.into())
}
#[derive(Clone, Debug, Default)]
pub(crate) struct Args {
    pub(crate) positionals: Vec<String>,
    pub(crate) flags: HashMap<String, String>,
    pub(crate) bools: HashSet<String>,
}
impl Args {
    pub(crate) fn parse(tokens: &[String]) -> Result<Self, CliError> {
        let mut args = Args::default();
        let mut index = 0_usize;
        let mut positional_only = false;
        while index < tokens.len() {
            let token = &tokens[index];
            if positional_only {
                args.positionals.push(token.clone());
                index += 1;
                continue;
            }
            if token == "--" {
                positional_only = true;
                index += 1;
                continue;
            }
            if let Some(long) = token.strip_prefix("--") {
                if long.is_empty() {
                    positional_only = true;
                    index += 1;
                    continue;
                }
                let (name, inline_value) = long
                    .split_once('=')
                    .map_or((long.to_owned(), None), |(n, v)| {
                        (n.to_owned(), Some(v.to_owned()))
                    });
                if BOOL_FLAGS.contains(&name.as_str()) {
                    if inline_value.is_some() {
                        return Err(usage(format!(
                            "--{name} does not take a value; run `screenfast --help` for usage"
                        )));
                    }
                    args.bools.insert(name);
                    index += 1;
                    continue;
                }
                let value = match inline_value {
                    Some(value) => {
                        index += 1;
                        value
                    }
                    None => {
                        let next = tokens
                            .get(index + 1)
                            .filter(|v| !v.starts_with("--"))
                            .ok_or_else(|| {
                                usage(format!(
                                    "--{name} needs a value; run `screenfast --help` for usage"
                                ))
                            })?;
                        index += 2;
                        next.clone()
                    }
                };
                args.flags.insert(name, value);
                continue;
            }
            if token.starts_with('-') && token.len() > 1 && token != "-" {
                let is_number =
                    matches!(token[1..].chars().next(), Some(ch) if ch.is_ascii_digit());
                if is_number {
                    args.positionals.push(token.clone());
                    index += 1;
                    continue;
                }
                return Err(usage(format!(
                    "unknown flag {token}; run `screenfast --help` for usage"
                )));
            }
            args.positionals.push(token.clone());
            index += 1;
        }
        Ok(args)
    }
    pub(crate) fn get(&self, name: &str) -> Option<&str> {
        self.flags.get(name).map(String::as_str)
    }
    pub(crate) fn has(&self, name: &str) -> bool {
        self.bools.contains(name) || self.flags.contains_key(name)
    }
    pub(crate) fn pos(&self, what: &str) -> Result<String, CliError> {
        self.require_positionals(1, what)?;
        Ok(self.positionals[0].clone())
    }
    pub(crate) fn require_positionals(&self, count: usize, what: &str) -> Result<(), CliError> {
        if self.positionals.len() < count {
            return Err(usage(format!(
                "{what} is required; run `screenfast --help` for usage"
            )));
        }
        Ok(())
    }
}
pub(crate) fn opt_f64(args: &Args, name: &str) -> Result<Option<f64>, CliError> {
    args.get(name).map(|raw| parse_f64(name, raw)).transpose()
}
pub(crate) fn req_f64(args: &Args, name: &str) -> Result<f64, CliError> {
    let raw = args.get(name).ok_or_else(|| {
        usage(format!(
            "--{name} is required; run `screenfast --help` for usage"
        ))
    })?;
    parse_f64(name, raw)
}
pub(crate) fn opt_u32(args: &Args, name: &str) -> Result<Option<u32>, CliError> {
    args.get(name)
        .map(|raw| {
            raw.trim()
                .parse::<u32>()
                .map_err(|_| usage(format!("--{name} must be a whole number, got `{raw}`")))
        })
        .transpose()
}
pub(crate) fn opt_bool(args: &Args, name: &str) -> Result<Option<bool>, CliError> {
    args.get(name).map(|raw| parse_bool(name, raw)).transpose()
}
fn parse_f64(name: &str, raw: &str) -> Result<f64, CliError> {
    let value: f64 = raw
        .trim()
        .parse()
        .map_err(|_| usage(format!("--{name} must be a number, got `{raw}`")))?;
    if !value.is_finite() {
        return Err(usage(format!(
            "--{name} must be a finite number, got `{raw}`"
        )));
    }
    Ok(value)
}
pub(crate) fn parse_bool(name: &str, raw: &str) -> Result<bool, CliError> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "true" | "yes" | "1" | "on" => Ok(true),
        "false" | "no" | "0" | "off" => Ok(false),
        _ => Err(usage(format!(
            "--{name} must be true or false, got `{raw}`"
        ))),
    }
}
pub(crate) fn parse_choice<T: Copy>(
    raw: &str,
    flag: &str,
    expected: &str,
    table: &[(&str, T)],
) -> Result<T, CliError> {
    let lower = raw.to_ascii_lowercase();
    table
        .iter()
        .find(|(name, _)| *name == lower)
        .map(|(_, value)| *value)
        .ok_or_else(|| usage(format!("{flag} must be {expected}, got `{lower}`")))
}
pub(crate) fn non_negative(name: &str, value: f64) -> Result<f64, CliError> {
    if value < 0.0 {
        return Err(usage(format!("--{name} must be >= 0, got {value}")));
    }
    Ok(value)
}
pub(crate) fn require_range(args: &Args) -> Result<(f64, f64), CliError> {
    let start = non_negative("start", req_f64(args, "start")?)?;
    let end = req_f64(args, "end")?;
    if end <= start {
        return Err(usage("--end must be after --start"));
    }
    Ok((start, end))
}
pub(crate) fn req_num(args: &Args, name: &str, rule: NumRule) -> Result<f64, CliError> {
    let value = req_f64(args, name)?;
    rule.check(name, value)?;
    Ok(value)
}
pub(crate) fn require_text(args: &Args, name: &str) -> Result<String, CliError> {
    let value = args
        .get(name)
        .ok_or_else(|| {
            usage(format!(
                "--{name} is required; run `screenfast --help` for usage"
            ))
        })?
        .to_owned();
    if value.trim().is_empty() {
        return Err(usage(format!("--{name} must not be empty")));
    }
    Ok(value)
}
pub(crate) enum NumRule {
    Any,
    NonNegative,
    Positive,
    AtLeast(f64),
    NonNegativeGot,
    Unit,
    UnitPositive,
    Range(f64, f64, &'static str),
}
impl NumRule {
    pub(crate) fn check(&self, name: &str, value: f64) -> Result<(), CliError> {
        match self {
            Self::Any => Ok(()),
            Self::NonNegative if value < 0.0 => Err(usage(format!("--{name} must be >= 0"))),
            Self::Positive if value <= 0.0 => Err(usage(format!("--{name} must be positive"))),
            Self::AtLeast(min) if value < *min => Err(usage(format!("--{name} must be >= {min}"))),
            Self::NonNegativeGot if value < 0.0 => {
                Err(usage(format!("--{name} must be >= 0, got {value}")))
            }
            Self::UnitPositive if !(0.0..=1.0).contains(&value) || value <= 0.0 => {
                Err(usage(format!("--{name} must be between 0 and 1")))
            }
            Self::Unit if !(0.0..=1.0).contains(&value) => Err(usage(format!(
                "--{name} must be between 0 and 1, got {value}"
            ))),
            Self::Range(min, max, message) if !(*min..=*max).contains(&value) => {
                Err(usage((*message).to_owned()))
            }
            _ => Ok(()),
        }
    }
}
pub(crate) enum Setting<T> {
    Bool(&'static str, fn(&mut T, bool)),
    Num(&'static str, fn(&mut T, f64), NumRule),
    Str(&'static str, fn(&mut T, &str) -> Result<(), CliError>),
}
pub(crate) fn mutate_settings<T>(
    args: &Args,
    target: &mut T,
    table: &[Setting<T>],
) -> Result<bool, CliError> {
    let mut changed = false;
    for setting in table {
        match setting {
            Setting::Bool(name, assign) => {
                if let Some(value) = opt_bool(args, name)? {
                    assign(target, value);
                    changed = true;
                }
            }
            Setting::Num(name, assign, rule) => {
                if let Some(raw) = args.get(name) {
                    let value = parse_f64(name, raw)?;
                    rule.check(name, value)?;
                    assign(target, value);
                    changed = true;
                }
            }
            Setting::Str(name, assign) => {
                if let Some(raw) = args.get(name) {
                    assign(target, raw)?;
                    changed = true;
                }
            }
        }
    }
    Ok(changed)
}
pub(crate) fn apply_num<T>(
    args: &Args,
    name: &str,
    target: &mut T,
    assign: fn(&mut T, f64),
    rule: NumRule,
) -> Result<bool, CliError> {
    let Some(raw) = args.get(name) else {
        return Ok(false);
    };
    let value = parse_f64(name, raw)?;
    rule.check(name, value)?;
    assign(target, value);
    Ok(true)
}
pub(crate) fn apply_bool<T>(
    args: &Args,
    name: &str,
    target: &mut T,
    assign: fn(&mut T, bool),
) -> Result<bool, CliError> {
    let Some(value) = opt_bool(args, name)? else {
        return Ok(false);
    };
    assign(target, value);
    Ok(true)
}
pub(crate) fn positive_u32(args: &Args, name: &str) -> Result<Option<u32>, CliError> {
    let value = opt_u32(args, name)?;
    if value == Some(0) {
        return Err(usage(format!("--{name} must be positive")));
    }
    Ok(value)
}
pub(crate) fn positive_f64(args: &Args, name: &str) -> Result<Option<f64>, CliError> {
    let value = opt_f64(args, name)?;
    if value.is_some_and(|value| value <= 0.0) {
        return Err(usage(format!("--{name} must be positive")));
    }
    Ok(value)
}
