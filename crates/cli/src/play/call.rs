//! A rendered command is never reparsed by a shell. Both the trace and
//! execution consume the same OS argument vector.
use std::{
    ffi::OsStr,
    io::{self, Write},
    path::Path,
    process::{Command, Stdio},
};

pub(super) type Result<T> = std::result::Result<T, String>;

pub(crate) fn cli(config: Option<&Path>, words: &[&str]) -> Result<Command> {
    let mut cmd = Command::new(std::env::current_exe().map_err(|e| e.to_string())?);
    if let Some(path) = config {
        cmd.arg("--config").arg(path);
    }
    cmd.args(words);
    Ok(cmd)
}

pub(crate) fn render(cmd: &Command) -> Result<String> {
    let word = |w: &OsStr| {
        w.to_str()
            .filter(|s| !s.chars().any(char::is_control))
            .map(crate::params::quote)
            .ok_or_else(|| "Cannot display command safely. Check the input or path.".to_string())
    };
    let mut words = vec![word(cmd.get_program())?];
    for arg in cmd.get_args() {
        words.push(word(arg)?);
    }
    let prefix = if cfg!(windows) { "& " } else { "" };
    Ok(format!("{prefix}{}", words.join(" ")))
}

pub(super) fn announce(cmd: &Command) -> Result<()> {
    let line = render(cmd)?;
    let mut err = io::stderr().lock();
    writeln!(err, "{line}")
        .and_then(|_| err.flush())
        .map_err(|e| e.to_string())
}

pub(crate) fn run(cmd: &mut Command) -> Result<()> {
    announce(cmd)?;
    let status = cmd.status().map_err(|e| e.to_string())?;
    if status.success() {
        Ok(())
    } else {
        Err(status.to_string())
    }
}

pub(crate) fn read(cmd: &mut Command) -> Result<Vec<u8>> {
    let transient = super::ui::active() && !cmd.get_args().any(|a| a == "--remember");
    if transient {
        super::ui::loading(&render(cmd)?).map_err(|e| e.to_string())?;
    } else {
        announce(cmd)?;
    }
    let out = cmd
        .stdin(Stdio::null())
        .stderr(if transient {
            Stdio::piped()
        } else {
            Stdio::inherit()
        })
        .output();
    if transient {
        eprint!("\r\x1b[J");
    }
    let out = out.map_err(|e| e.to_string())?;
    if transient && !out.stderr.is_empty() {
        io::stderr()
            .write_all(&out.stderr)
            .map_err(|e| e.to_string())?;
    }
    if !out.status.success() {
        return Err(out.status.to_string());
    }
    Ok(out.stdout)
}

pub(crate) fn json<T: serde::de::DeserializeOwned>(cmd: &mut Command) -> Result<T> {
    serde_json::from_slice(&read(cmd)?).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn trace_quotes_the_actual_arguments_and_rejects_control_codes() {
        let mut cmd = Command::new("openkart");
        cmd.args(["run", "--client", "my 'pack' $(echo x)"]);
        let before = cmd.get_args().collect::<Vec<_>>();
        let line = render(&cmd).unwrap();
        assert!(line.ends_with(&crate::params::quote("my 'pack' $(echo x)")));
        assert_eq!(before, cmd.get_args().collect::<Vec<_>>());
        cmd.arg("a\nb");
        assert!(render(&cmd).is_err());
    }
}
