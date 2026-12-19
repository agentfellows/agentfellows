//! The arguments of a command for what the system holds, such as
//! `fella skills add ./brand-voice --name brand-voice --json`: words in
//! order, and options that may come anywhere among them.

use std::path::PathBuf;

/// A command's words and options, read by hand as the rest of fella's.
pub struct Args {
    /// The words that are not options, in order: `add`, `./brand-voice`.
    pub words: Vec<String>,
    /// Each option given, with its value when it takes one.
    options: Vec<(String, Option<String>)>,
}

impl Args {
    /// Reads `args`. `with_value` names the options that take a value,
    /// such as `--name`; any other option is a switch, such as `--json`.
    /// An option neither of the two kinds knows is refused.
    pub fn read(args: &[String], with_value: &[&str], switches: &[&str]) -> Result<Args, String> {
        let mut out = Args {
            words: Vec::new(),
            options: Vec::new(),
        };
        let mut it = args.iter();
        while let Some(a) = it.next() {
            // `-c` is fella's short name for `--config`, as for `up`.
            let a = if a == "-c" { "--config" } else { a.as_str() };
            if with_value.contains(&a) || a == "--config" {
                let value = it.next().ok_or(format!("{a} needs a value"))?;
                out.options.push((a.to_string(), Some(value.clone())));
            } else if switches.contains(&a) {
                out.options.push((a.to_string(), None));
            } else if a.starts_with('-') {
                return Err(format!("unknown option {a}; see fella help"));
            } else {
                out.words.push(a.to_string());
            }
        }
        Ok(out)
    }

    /// Whether the switch `name` was given.
    pub fn has(&self, name: &str) -> bool {
        self.options.iter().any(|(n, _)| n == name)
    }

    /// The value of the option `name`, the last one when it was given twice.
    pub fn value(&self, name: &str) -> Option<&str> {
        self.options
            .iter()
            .rev()
            .find(|(n, _)| n == name)
            .and_then(|(_, v)| v.as_deref())
    }

    /// The system file, which names the system's folder: `--config`, or
    /// `FELLA_CONFIG`, or `fella.toml` here.
    pub fn config(&self) -> PathBuf {
        match self.value("--config") {
            Some(c) => PathBuf::from(c),
            None => std::env::var_os("FELLA_CONFIG")
                .map(PathBuf::from)
                .unwrap_or(PathBuf::from("fella.toml")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(s: &[&str]) -> Vec<String> {
        s.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn words_and_options_mix() {
        let a = Args::read(
            &strings(&[
                "add",
                "--name",
                "voice",
                "./skill",
                "--json",
                "-c",
                "d/fella.toml",
            ]),
            &["--name"],
            &["--json"],
        )
        .unwrap();
        assert_eq!(a.words, ["add", "./skill"]);
        assert_eq!(a.value("--name"), Some("voice"));
        assert!(a.has("--json"));
        assert!(!a.has("--yes"));
        assert_eq!(a.config(), PathBuf::from("d/fella.toml"));
    }

    #[test]
    fn refuses_what_it_does_not_know() {
        assert!(Args::read(&strings(&["--force"]), &[], &["--json"]).is_err());
        assert!(Args::read(&strings(&["--name"]), &["--name"], &[]).is_err());
    }
}
