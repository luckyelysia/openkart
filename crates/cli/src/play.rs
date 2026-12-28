//! Terminal front end. Catalogs, checks, writes and launches all go through
//! printable commands. Keep input and navigation here, game rules elsewhere.
pub(crate) mod call;
pub(crate) mod picker;
mod race;
mod room;
use crate::{player_text as text, Cli, Command, RecordMode, RunArgs};
use call::{cli, json, run};
use serde_json::Value;
use std::{
    ffi::OsString,
    io::{self, Write},
    path::{Path, PathBuf},
    process::Command as Process,
};

pub(super) fn story_entry(cli: &Cli, argv: &[OsString]) -> Option<Result<(), String>> {
    let args = match &cli.command {
        Some(Command::Run { args, .. }) => args,
        None => &cli.run,
        _ => return None,
    };
    if !matches!(args.story.as_deref(), Some("play" | "resume")) {
        return None;
    }
    Some(
        cli.validate()
            .map_err(str::to_owned)
            .and_then(|()| story(cli.config_path.as_deref(), args, argv)),
    )
}

fn story(config: Option<&Path>, args: &RunArgs, argv: &[OsString]) -> Result<(), String> {
    if args.content.is_some() {
        return Err(text("need_data").into());
    }
    let mut saved = crate::progress::Story::default();
    if args.records != Some(RecordMode::Off) && !args.headless && args.screenshot.is_none() {
        let mut cmd = cli(config, &["progress", "--story-only", "--json"])?;
        if let Some(path) = &args.client {
            cmd.arg("--client").arg(path);
        }
        if args.no_profile {
            cmd.arg("--no-profile");
        } else if let Some(path) = &args.profile {
            cmd.arg("--profile").arg(path);
        }
        saved = json(&mut cmd)?;
    } else if args.story.as_deref() == Some("resume") {
        return Err(text("no_history").into());
    }
    let selected = if args.story.as_deref() == Some("resume") {
        saved.last.ok_or(text("no_story"))?
    } else {
        let chosen = crate::launch::story_menu::choose(&saved, |chapter| {
            let mut cmd = cli(config, &["run", "--story"])?;
            cmd.arg(chapter.map_or_else(|| "list".into(), |ch| format!("list:{ch}")));
            if let Some(path) = &args.client {
                cmd.arg("--client").arg(path);
            }
            if let Some(region) = args.region {
                cmd.arg("--region")
                    .arg(serde_json::json!(region).as_str().unwrap());
            }
            json(&mut cmd)
        })?;
        let Some(id) = chosen else { return Ok(()) };
        id
    };
    if !selected.contains(':') || selected.starts_with("list:") {
        return Err("Invalid story selector".into());
    }
    // Reuse the original arguments for every optional launch flag, including
    // --story=play and config paths placed before the subcommand.
    let mut words = argv.to_vec();
    let index = words
        .iter()
        .position(|w| w == "--story" || w.to_str().is_some_and(|s| s.starts_with("--story=")))
        .ok_or("Missing --story")?;
    if words[index] == "--story" {
        words[index + 1] = selected.into();
    } else {
        words[index] = format!("--story={selected}").into();
    }
    run(cli(None, &[])?.args(words))
}

struct Menu<'a> {
    config: Option<&'a Path>,
    data: PathBuf,

    last: race::Race,
    room: room::Room,
}

fn ask(key: &str, default: &str) -> Result<String, String> {
    eprint!("{}", text(key));
    if !default.is_empty() {
        eprint!(" [{default}]");
    }
    eprint!(" > ");
    io::stderr().flush().map_err(|e| e.to_string())?;
    let mut line = String::new();
    if io::stdin()
        .read_line(&mut line)
        .map_err(|e| e.to_string())?
        == 0
    {
        return Ok("q".into());
    }
    use io::IsTerminal;
    if !io::stdin().is_terminal() || !io::stderr().is_terminal() {
        eprintln!();
    }
    let value = line.trim();
    Ok(if value.is_empty() { default } else { value }.to_string())
}

impl Menu<'_> {
    fn command(&self, words: &[&str]) -> Result<Process, String> {
        let mut cmd = cli(self.config, words)?;
        cmd.arg("--client").arg(&self.data);
        Ok(cmd)
    }
    fn story(&self, resume: bool) -> Result<(), String> {
        let id = if resume { "resume" } else { "play" };
        let cmd = self.command(&["run", "--story", id])?;
        let argv = cmd.get_args().map(|s| s.to_owned()).collect::<Vec<_>>();
        let args = RunArgs {
            story: Some(id.into()),
            client: Some(self.data.clone()),
            ..Default::default()
        };
        story(self.config, &args, &argv)
    }
    fn select(&self, kind: &str) -> Result<Option<String>, String> {
        let items: Vec<Value> = json(&mut self.command(&["list", kind, "--json"])?)?;
        let rows: Vec<_> = items
            .into_iter()
            .map(|item| picker::Row {
                id: item["id"].as_str().unwrap_or_default().to_string(),
                label: item["name"].as_str().unwrap_or_default().to_string(),
                blocked: None,
            })
            .collect();
        match picker::pick(
            &rows,
            text(kind),
            false,
            None,
            &mut io::stdin().lock(),
            &mut io::stderr().lock(),
        )
        .map_err(|e| e.to_string())?
        {
            picker::Choice::Pick(i) => Ok(Some(rows[i].id.clone())),
            _ => Ok(None),
        }
    }
}

fn setup(config: Option<&Path>, existing: bool) -> Result<Option<PathBuf>, String> {
    loop {
        let path = ask("data", "")?;
        if matches!(path.as_str(), "b" | "q") {
            return Ok(None);
        }
        if path.is_empty() {
            continue;
        }
        let mut check = cli(None, &["run", "--dry-run", "--one-shot", "--client"])?;
        if call::read(check.arg(&path)).is_err() {
            continue;
        }
        let action = ask("save", "n")?;
        match action.as_str() {
            "y" | "Y" => {
                let mut save = cli(
                    config,
                    &["config", if existing { "set" } else { "init" }, "--client"],
                )?;
                run(save.arg(&path))?;
            }
            "b" | "q" => return Ok(None),
            _ => {}
        }
        return Ok(Some(PathBuf::from(path)));
    }
}

pub(super) fn start(config: Option<&Path>, client: Option<PathBuf>) -> Result<(), String> {
    let shown: Value = serde_yaml::from_slice(&call::read(&mut cli(config, &["config", "show"])?)?)
        .map_err(|e| e.to_string())?;
    let path = PathBuf::from(shown["config"].as_str().ok_or("Missing config path")?);
    let data = client.or_else(|| shown["client"].as_str().map(PathBuf::from));
    let data = match data {
        Some(path) if path.join("aaa.pk").is_file() => path,
        invalid => {
            if let Some(dir) = invalid {
                let _ = call::read(
                    cli(None, &["run", "--dry-run", "--one-shot", "--client"])?.arg(dir),
                );
            }
            let Some(dir) = setup(config, path.exists())? else {
                return Ok(());
            };
            dir
        }
    };
    let mut menu = Menu {
        config,
        data,
        last: Default::default(),
        room: Default::default(),
    };
    loop {
        eprintln!("\nOpenKart · {}", menu.data.display());
        let action = ask("home", "")?;
        let result = match action.as_str() {
            "1" => menu.race(false),
            "2" => lessons(config, Some(&menu.data), None, None, None, false),
            "3" => menu.story(false),
            "4" => menu.network(),
            "5" => run(&mut menu.command(&["progress"])?),
            "6" => match ask("settings", "")?.as_str() {
                "1" => run(&mut cli(config, &["config", "show"])?),
                "2" => setup(config, path.exists()).map(|data| {
                    if let Some(data) = data {
                        menu.data = data;
                        menu.last = Default::default();
                        menu.room = Default::default();
                    }
                }),
                _ => continue,
            },
            "r" => menu.story(true),
            "l" => menu.race(true),
            "q" | "b" => return Ok(()),
            _ => Err(text("invalid").into()),
        };
        if let Err(e) = result {
            eprintln!("openkart: {e}");
        }
    }
}

pub(super) fn lessons(
    config: Option<&Path>,
    client: Option<&Path>,
    profile: Option<&Path>,
    kart: Option<&str>,
    character: Option<&str>,
    check: bool,
) -> Result<(), String> {
    use picker::{Choice, Row};
    let base = || {
        let mut cmd = call::cli(config, &["lesson"])?;
        if let Some(path) = client {
            cmd.arg("--client").arg(path);
        }
        if let Some(path) = profile {
            cmd.arg("--profile").arg(path);
        }
        Ok::<_, String>(cmd)
    };
    let entries: Vec<crate::lesson::Entry> = call::json(base()?.arg("--json"))?;
    if entries.is_empty() {
        eprintln!("{}", crate::player_text("no_courses"));
        return Ok(());
    }
    let rows: Vec<_> = entries
        .iter()
        .map(|e| Row {
            id: e.id.clone(),
            label: e.label(),
            blocked: (!e.supported).then(|| crate::player_text("unavailable").into()),
        })
        .collect();
    let Choice::Pick(i) = picker::pick(
        &rows,
        crate::player_text("courses"),
        false,
        None,
        &mut io::stdin().lock(),
        &mut io::stderr().lock(),
    )
    .map_err(|e| e.to_string())?
    else {
        return Ok(());
    };
    let mut launch = base()?;
    launch.arg(&rows[i].id);
    if let Some(k) = kart {
        launch.arg("--kart").arg(k);
    }
    if let Some(c) = character {
        launch.arg("--character").arg(c);
    }
    if check {
        launch.arg("--check");
    }
    call::run(&mut launch)
}
