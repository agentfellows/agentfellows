//! The command line's arguments: a command, `--name value` flags, and
//! positional values. Written by hand to keep the program's dependencies to
//! the library's own.

/// What the program was given.
pub struct Args {
    pub command: String,
    flags: Vec<(String, String)>,
    pub positional: Vec<String>,
}

impl Args {
    /// Reads `words`, the program's arguments without its name. A flag
    /// takes the next word as its value, or is written `--name=value`.
    pub fn parse(words: impl IntoIterator<Item = String>) -> Result<Args, String> {
        let mut words = words.into_iter();
        let mut command = None;
        let mut flags = Vec::new();
        let mut positional = Vec::new();
        while let Some(word) = words.next() {
            if let Some(name) = word.strip_prefix("--") {
                if name == "help" {
                    command = Some("help".to_string());
                    continue;
                }
                let (name, value) = match name.split_once('=') {
                    Some((n, v)) => (n.to_string(), v.to_string()),
                    None => {
                        let value = words
                            .next()
                            .ok_or_else(|| format!("--{name} needs a value"))?;
                        (name.to_string(), value)
                    }
                };
                flags.push((name, value));
            } else if command.is_none() {
                command = Some(word);
            } else {
                positional.push(word);
            }
        }
        Ok(Args {
            command: command.unwrap_or_else(|| "help".to_string()),
            flags,
            positional,
        })
    }

    /// Refuses any flag not in `allowed`, so a mistyped flag is not
    /// silently ignored.
    pub fn only(&self, allowed: &[&str]) -> Result<(), String> {
        match self
            .flags
            .iter()
            .find(|(n, _)| !allowed.contains(&n.as_str()))
        {
            Some((name, _)) => Err(format!(
                "{} does not take --{name}; see agent-lore help",
                self.command
            )),
            None => Ok(()),
        }
    }

    /// The flag's value, if given; the last one wins.
    pub fn one(&self, name: &str) -> Option<&str> {
        self.flags
            .iter()
            .rev()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }

    /// Every value given for a flag that may repeat, in order.
    pub fn all(&self, name: &str) -> Vec<&str> {
        self.flags
            .iter()
            .filter(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
            .collect()
    }

    pub fn required(&self, name: &str) -> Result<&str, String> {
        self.one(name)
            .ok_or_else(|| format!("{} needs --{name}", self.command))
    }

    /// A flag's value as a number, if given.
    pub fn number<T: std::str::FromStr>(&self, name: &str) -> Result<Option<T>, String> {
        match self.one(name) {
            Some(v) => v
                .parse()
                .map(Some)
                .map_err(|_| format!("--{name} must be a number, not {v:?}")),
            None => Ok(None),
        }
    }

    /// The single positional value the command needs, named `what` in the
    /// error when it is missing.
    pub fn positional_one(&self, what: &str) -> Result<&str, String> {
        match self.positional.as_slice() {
            [one] => Ok(one),
            [] => Err(format!("{} needs {what}", self.command)),
            _ => Err(format!(
                "{} takes one {what}; quote text with spaces",
                self.command
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(line: &str) -> Args {
        Args::parse(line.split(' ').map(str::to_string)).unwrap()
    }

    #[test]
    fn reads_command_flags_and_values() {
        let a = parse("recall --scope a --scope=b --limit 3 suppliers");
        assert_eq!(a.command, "recall");
        assert_eq!(a.all("scope"), vec!["a", "b"]);
        assert_eq!(a.number::<usize>("limit").unwrap(), Some(3));
        assert_eq!(a.positional, vec!["suppliers"]);
        assert!(a.only(&["scope", "limit"]).is_ok());
        assert!(a.only(&["scope"]).is_err());
    }

    #[test]
    fn a_flag_needs_its_value() {
        assert!(Args::parse(["list".to_string(), "--scope".to_string()]).is_err());
    }

    #[test]
    fn nothing_means_help() {
        assert_eq!(Args::parse(Vec::<String>::new()).unwrap().command, "help");
    }
}
