use super::{Browser, Story};
use crate::{launch, params, Cli, Command, ResolvedConfig};
use clap::Parser;
use openkart_runtime::{story, Outcome, Region};

#[test]
#[ignore = "requires the P3563 CN client pack"]
fn story_p3563_pass_refreshes_open_chapter() -> Result<(), String> {
    let data = std::path::PathBuf::from(std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap());
    let home = tempfile::tempdir().unwrap();
    let dir = home.path().join("progress");
    let mut browser = Browser::default();
    let mut log = Vec::new();
    let selected = browser
        .choose_with(
            &Story::read(&dir)?,
            |chapter| story::list(&data, Region::Cn, chapter),
            &mut &b"chapter_tomb\n2\n"[..],
            &mut log,
        )?
        .unwrap();
    let badge = format!("[{}]", crate::player_text("passed"));
    assert!(!String::from_utf8(log).unwrap().contains(&badge));

    // Drive the selected mission with the CLI's steering inputs. The pilot
    // supplies inputs only. Headless launches never save progress.
    let cli = Cli::try_parse_from([
        "openkart",
        "run",
        "--story",
        &selected,
        "--headless",
        "--story-drive",
        "--client",
        data.to_str().unwrap(),
    ])
    .unwrap();
    let Some(Command::Run { mut args, .. }) = cli.command else {
        unreachable!()
    };
    let resolved = ResolvedConfig::from_file(&home.path().join("config.yaml"), None)?;
    let mut request = args.request(&resolved)?;
    request.admit(&mut args, None)?;
    let records = launch::records_policy(&args, &request.ghost)?;
    let prepared = params::prepare(&resolved, &data, &mut request, &mut args, None)?;
    let (race, _, _) = launch::load_race(prepared, &request, &resolved, &args, None, records)?;
    let summary = race.run_headless(24_000)?;
    assert!(matches!(summary.outcome, Outcome::Finished));
    let report = summary.story.unwrap();
    assert_eq!(report.reason, Some("finishLine"));
    assert_eq!(report.passed, Some(true));

    // Exercise both sides of the desktop save boundary with that report.
    launch::record_story(None, &report);
    assert!(!dir.exists());
    launch::record_story(Some(&dir), &report);
    let saved = Story::read(&dir)?;
    assert_eq!(saved.last.as_ref(), Some(&report.mission));
    assert_eq!(saved.passed.len(), 1);
    assert!(saved.passed.contains(&report.mission));
    let mut log = Vec::new();
    let resumed = browser.choose_with(
        &saved,
        |_| panic!("returning to the open chapter must reuse its catalog"),
        &mut &b"b\nr\n"[..],
        &mut log,
    )?;
    assert_eq!(resumed.as_ref(), Some(&report.mission));
    let log = String::from_utf8(log).unwrap();
    assert!(
        log.contains(&format!("2  {}  {badge}", report.title)),
        "{log}"
    );
    Ok(())
}
