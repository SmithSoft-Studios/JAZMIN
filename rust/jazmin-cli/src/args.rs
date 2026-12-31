//! A tiny argument reader, so the tool needs no argument-parsing crate.
//!
//! Each `--name` is either a boolean flag (one of the names the command declares) or an option that takes the next
//! token; `--name=value` always gives the value inline. Everything else is a positional. Unknown `--name` taking a
//! value is still read, so a command validates the names it cares about and reports the rest.

use std::collections::{HashMap, HashSet};

pub struct Parsed {
    pub positional: Vec<String>,
    options: HashMap<String, String>,
    flags: HashSet<String>,
}

impl Parsed {
    /// The value of `--name`, if it was given.
    pub fn opt(&self, name: &str) -> Option<&str> {
        self.options.get(name).map(String::as_str)
    }

    /// Whether the boolean flag `--name` was given.
    pub fn flag(&self, name: &str) -> bool {
        self.flags.contains(name)
    }

    /// Every `--name` seen, so a command can reject one it does not know.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.options.keys().chain(self.flags.iter()).map(String::as_str)
    }
}

/// Reads `args` (without the command word), told which `--names` are boolean flags.
pub fn parse(args: &[String], booleans: &[&str]) -> Result<Parsed, String> {
    let mut positional = Vec::new();
    let mut options = HashMap::new();
    let mut flags = HashSet::new();
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        if let Some(rest) = arg.strip_prefix("--") {
            if rest.is_empty() {
                // "--" ends the options: the remainder is positional.
                positional.extend(args[i + 1..].iter().cloned());
                break;
            } else if let Some((name, value)) = rest.split_once('=') {
                options.insert(name.to_owned(), value.to_owned());
            } else if booleans.contains(&rest) {
                flags.insert(rest.to_owned());
            } else {
                i += 1;
                let value = args.get(i).ok_or_else(|| format!("--{rest} needs a value"))?;
                options.insert(rest.to_owned(), value.clone());
            }
        } else {
            positional.push(arg.clone());
        }
        i += 1;
    }
    Ok(Parsed { positional, options, flags })
}
