//! Secrets — keys, passwords, unlock tokens — from a file, an environment variable or stdin, **never** from a bare
//! argument, which is world-readable (`ps`, `/proc`). A `--<name>` option that would take a secret value is simply
//! not offered, so there is no way to put one on the command line.

use std::io::Read;

use jazmin::OpenOptions;

use crate::args::Parsed;
use crate::Fail;

/// Stdin is a single stream: at most one secret may come from it.
#[derive(Default)]
pub struct StdinOnce {
    used: bool,
}

/// A secret named `name`, from `--<name>-file`, `--<name>-env` or `--<name>-stdin`; `None` if none was given. A
/// single trailing newline is dropped from a file or stdin (editors and `echo` add one); an environment variable is
/// taken as-is.
pub fn resolve(p: &Parsed, name: &str, stdin: &mut StdinOnce) -> Result<Option<String>, Fail> {
    let file = p.opt(&format!("{name}-file"));
    let env = p.opt(&format!("{name}-env"));
    let use_stdin = p.flag(&format!("{name}-stdin"));
    if u8::from(file.is_some()) + u8::from(env.is_some()) + u8::from(use_stdin) > 1 {
        return Err(Fail::Usage(format!("give only one of --{name}-file, --{name}-env, --{name}-stdin")));
    }
    if let Some(path) = file {
        let text = std::fs::read_to_string(path).map_err(|e| Fail::Usage(format!("cannot read --{name}-file {path}: {e}")))?;
        Ok(Some(without_newline(text)))
    } else if let Some(var) = env {
        let text = std::env::var(var).map_err(|_| Fail::Usage(format!("--{name}-env {var} is not set")))?;
        Ok(Some(text))
    } else if use_stdin {
        if stdin.used {
            return Err(Fail::Usage("only one secret can be read from stdin".to_owned()));
        }
        stdin.used = true;
        let mut text = String::new();
        std::io::stdin()
            .read_to_string(&mut text)
            .map_err(|e| Fail::Usage(format!("cannot read --{name}-stdin: {e}")))?;
        Ok(Some(without_newline(text)))
    } else {
        Ok(None)
    }
}

/// The options to open a file with: the key, password and unlock token, each resolved as a secret.
pub fn open_options(p: &Parsed) -> Result<OpenOptions, Fail> {
    let mut stdin = StdinOnce::default();
    Ok(OpenOptions {
        key: resolve(p, "key", &mut stdin)?,
        password: resolve(p, "password", &mut stdin)?,
        unlock_token: resolve(p, "unlock-token", &mut stdin)?,
        ..OpenOptions::default()
    })
}

fn without_newline(mut text: String) -> String {
    if text.ends_with('\n') {
        text.pop();
        if text.ends_with('\r') {
            text.pop();
        }
    }
    text
}
