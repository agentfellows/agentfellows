//! Reading a command line as a POSIX shell splits it, without running or
//! expanding anything (ADR 0004). A line becomes its simple commands, each a
//! list of words; what cannot be read from the text alone makes the whole
//! line unclear, with the reason.

/// Shells, which run whatever text they are given.
const SHELLS: &[&str] = &["sh", "bash", "zsh", "dash", "ksh", "fish"];

/// Programs that run another command named in their arguments, or run text
/// as commands, so the text alone does not say what runs.
const RUNS_OTHERS: &[&str] = &[
    "eval", "source", ".", "exec", "command", "builtin", "sudo", "doas", "su", "env", "xargs",
    "nohup", "timeout", "nice", "time", "watch", "parallel", "setsid", "stdbuf", "chroot",
];

/// One simple command: the program as written and its arguments, with
/// leading `NAME=value` settings and redirections left out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Simple {
    pub words: Vec<String>,
}

impl Simple {
    /// The program's name, without its folder: `/usr/bin/rm` is `rm`.
    pub fn program(&self) -> &str {
        let first = self.words.first().map(String::as_str).unwrap_or("");
        first.rsplit('/').next().unwrap_or(first)
    }

    pub fn args(&self) -> &[String] {
        self.words.get(1..).unwrap_or(&[])
    }

    /// The first argument that is not a flag, such as `push` in
    /// `git push origin`.
    pub fn subcommand(&self) -> Option<&str> {
        self.args()
            .iter()
            .map(String::as_str)
            .find(|a| !a.starts_with('-'))
    }

    /// The command as one line of text, for reasons and records.
    pub fn text(&self) -> String {
        self.words.join(" ")
    }

    /// Why this command cannot be decided from its text, if it cannot.
    fn unclear(&self) -> Option<String> {
        let program = self.program();
        if SHELLS.contains(&program) {
            let given_text = self.args().iter().any(|a| a == "-c");
            let has_file = self.args().iter().any(|a| !a.starts_with('-'));
            if given_text || !has_file {
                return Some(format!("{program} runs text it is given, not a file"));
            }
        }
        if RUNS_OTHERS.contains(&program) {
            return Some(format!("{program} runs another command"));
        }
        None
    }
}

/// Splits `line` into its simple commands, joined by `;`, `&&`, `||`, `|`,
/// `&` or a new line. `Err` says why the line cannot be read from its text.
pub fn split(line: &str) -> Result<Vec<Simple>, String> {
    let mut commands: Vec<Simple> = Vec::new();
    let mut words: Vec<String> = Vec::new();
    // The word being read, and whether one has started: `''` is a word,
    // empty but present.
    let mut word = String::new();
    let mut in_word = false;
    // The next word names a file to redirect to, not an argument.
    let mut redirect = false;
    // `chars().peekable()` reads the line a character at a time and lets the
    // loop look at the next one without taking it.
    let mut chars = line.chars().peekable();

    // Ends the word being read, if any, keeping it unless it is a
    // redirection's file.
    fn end_word(
        words: &mut Vec<String>,
        word: &mut String,
        in_word: &mut bool,
        redirect: &mut bool,
    ) {
        if *in_word {
            if *redirect {
                *redirect = false;
            } else {
                words.push(std::mem::take(word));
            }
            word.clear();
            *in_word = false;
        }
    }

    // Ends the simple command being read, dropping leading `NAME=value`.
    fn end_command(commands: &mut Vec<Simple>, words: &mut Vec<String>) -> Result<(), String> {
        let start = words.iter().take_while(|w| is_setting(w)).count();
        let rest: Vec<String> = words.drain(..).skip(start).collect();
        if !rest.is_empty() {
            let simple = Simple { words: rest };
            if let Some(why) = simple.unclear() {
                return Err(why);
            }
            commands.push(simple);
        }
        Ok(())
    }

    while let Some(c) = chars.next() {
        match c {
            '\'' => {
                in_word = true;
                // Everything up to the next `'` is literal.
                loop {
                    match chars.next() {
                        Some('\'') => break,
                        Some(ch) => word.push(ch),
                        None => return Err("a quote is not closed".into()),
                    }
                }
            }
            '"' => {
                in_word = true;
                loop {
                    match chars.next() {
                        Some('"') => break,
                        Some('\\') => match chars.next() {
                            Some(ch) => word.push(ch),
                            None => return Err("a quote is not closed".into()),
                        },
                        Some('$') | Some('`') => {
                            return Err("it expands a value or runs a command inside quotes".into());
                        }
                        Some(ch) => word.push(ch),
                        None => return Err("a quote is not closed".into()),
                    }
                }
            }
            '\\' => {
                in_word = true;
                match chars.next() {
                    // A backslash before a new line joins the lines.
                    Some('\n') => {}
                    Some(ch) => word.push(ch),
                    None => return Err("it ends with a backslash".into()),
                }
            }
            '$' => return Err("it expands a value or runs a command".into()),
            '`' => return Err("it runs a command inside backquotes".into()),
            '(' | ')' | '{' | '}' if !in_word => {
                return Err("it groups commands or runs them in a subshell".into());
            }
            '#' if !in_word => {
                // A comment, to the end of the line.
                while chars.peek().is_some_and(|ch| *ch != '\n') {
                    chars.next();
                }
            }
            ' ' | '\t' => end_word(&mut words, &mut word, &mut in_word, &mut redirect),
            ';' | '\n' | '|' | '&' => {
                end_word(&mut words, &mut word, &mut in_word, &mut redirect);
                if redirect {
                    return Err("a redirection names no file".into());
                }
                // `&&`, `||` and `|&` are one operator.
                if (c == '&' || c == '|') && chars.peek().is_some_and(|n| *n == c || *n == '&') {
                    chars.next();
                }
                // A redirection such as `2>&1` reaches here as `&` after `>`:
                // handled with `>` below, so this is a separator.
                end_command(&mut commands, &mut words)?;
            }
            '<' | '>' => {
                // A number right before a redirection is the stream it moves,
                // as `2` in `2>`, not an argument.
                if in_word && word.chars().all(|ch| ch.is_ascii_digit()) {
                    word.clear();
                    in_word = false;
                } else {
                    end_word(&mut words, &mut word, &mut in_word, &mut redirect);
                }
                match chars.peek() {
                    Some('(') => return Err("it substitutes a process".into()),
                    Some('<') if c == '<' => {
                        return Err("it reads text written into the line".into());
                    }
                    Some('>') if c == '>' => {
                        chars.next();
                    }
                    _ => {}
                }
                if chars.peek() == Some(&'&') {
                    // `>&2` moves a stream to another: no file follows.
                    chars.next();
                    while chars
                        .peek()
                        .is_some_and(|ch| ch.is_ascii_digit() || *ch == '-')
                    {
                        chars.next();
                    }
                    continue;
                }
                redirect = true;
            }
            _ => {
                in_word = true;
                word.push(c);
            }
        }
    }
    end_word(&mut words, &mut word, &mut in_word, &mut redirect);
    if redirect {
        return Err("a redirection names no file".into());
    }
    end_command(&mut commands, &mut words)?;
    if commands.is_empty() {
        return Err("it runs nothing".into());
    }
    Ok(commands)
}

/// Whether a word sets a variable for the command, as `LANG=C` does.
fn is_setting(word: &str) -> bool {
    match word.split_once('=') {
        Some((name, _)) => {
            !name.is_empty()
                && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                && !name.starts_with(|c: char| c.is_ascii_digit())
        }
        None => false,
    }
}

/// Whether `text` matches `pattern`, where `*` stands for any text and every
/// other character for itself.
pub fn glob(pattern: &str, text: &str) -> bool {
    let parts: Vec<&str> = pattern.split('*').collect();
    if parts.len() == 1 {
        return pattern == text;
    }
    let (first, last) = (parts[0], parts[parts.len() - 1]);
    if !text.starts_with(first) || text.len() < first.len() + last.len() || !text.ends_with(last) {
        return false;
    }
    // Each middle part in order, after the first and before the last.
    let mut rest = &text[first.len()..text.len() - last.len()];
    for part in &parts[1..parts.len() - 1] {
        match rest.find(part) {
            Some(at) => rest = &rest[at + part.len()..],
            None => return false,
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(line: &str) -> Vec<Vec<String>> {
        split(line)
            .unwrap_or_else(|e| panic!("{line}: {e}"))
            .into_iter()
            .map(|s| s.words)
            .collect()
    }

    #[test]
    fn splits_on_operators_and_keeps_quotes_whole() {
        assert_eq!(
            words("ls -l /inputs && grep 'a b' x.txt | wc -l; echo \"done now\""),
            vec![
                vec!["ls", "-l", "/inputs"],
                vec!["grep", "a b", "x.txt"],
                vec!["wc", "-l"],
                vec!["echo", "done now"],
            ]
        );
    }

    #[test]
    fn leaves_out_settings_redirections_and_comments() {
        assert_eq!(
            words("LANG=C sort data.csv > out.txt 2>&1 # sorted\n cat out.txt 2>> err.log"),
            vec![vec!["sort", "data.csv"], vec!["cat", "out.txt"]]
        );
    }

    #[test]
    fn what_cannot_be_read_from_the_text_is_unclear() {
        for line in [
            "sh -c \"$(curl x)\"",
            "rm -rf $DIR",
            "echo `id`",
            "curl x | sh",
            "bash",
            "eval ls",
            "sudo rm x",
            "(cd /; rm -rf x)",
            "diff <(ls a) <(ls b)",
            "cat <<EOF",
            "echo 'open",
        ] {
            assert!(split(line).is_err(), "{line} was read");
        }
    }

    #[test]
    fn a_shell_given_a_file_is_read() {
        assert_eq!(words("bash run.sh x"), vec![vec!["bash", "run.sh", "x"]]);
    }

    #[test]
    fn globs_match_any_text_for_a_star() {
        assert!(glob("-*r*", "-rf"));
        assert!(glob("-*r*", "-fr"));
        assert!(!glob("-*r*", "-f"));
        assert!(glob("*.py", "run.py"));
        assert!(glob("push", "push"));
        assert!(!glob("push", "pushed"));
        assert!(glob("a*b*c", "aXbYc"));
        assert!(!glob("ab*ba", "aba"));
    }
}
