use super::{Browser, Story};
use crate::{launch, params, Cli, Command, ResolvedConfig};
use clap::Parser;
use openkart_runtime::{story, Outcome, Region};

#[test]
#[ignore = "requires the P3563 CN client pack"]
fn story_p3563_pass_refreshes_open_chapter() -> Result<(), String> {
    let data = std::path::PathBuf::from(std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap());
    let home = tempfile::tempdir().unwrap();
    let profile = home.path().join("rider.json");
    crate::Profile::default().create(&profile)?;
    let store = crate::progress::Store::new(&profile, Some(&profile), &data)?;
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
    let report = drive_story(&data, home.path(), &selected)?;
    assert_eq!(report.reason, Some("finishLine"));
    assert_eq!(report.passed, Some(true));

    // Exercise both sides of the desktop save boundary with that report.
    launch::record_story(None, &report);
    assert_eq!(store.story()?, Story::default());
    launch::record_story(Some(&store), &report);
    let saved = store.story()?;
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

#[test]
#[ignore = "requires the P3563 CN client pack"]
fn story_resume_keeps_explicit_difficulty_after_browsing_the_same_step() -> Result<(), String> {
    let data = std::path::PathBuf::from(std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap());
    let home = tempfile::tempdir().unwrap();
    let last = "chapter2:4:1";
    let dir = home.path();
    // A previous attempt on the alternate difficulty, without a recorded clear.
    std::fs::write(
        dir.join("story-v1.json"),
        serde_json::json!({"last": last, "passed": []}).to_string(),
    )
    .map_err(|e| e.to_string())?;
    let saved = Story::read(dir)?;
    let mut browser = Browser::default();
    let default = browser.choose_with(
        &saved,
        |chapter| story::list(&data, Region::Cn, chapter),
        &mut &b"chapter2\n4\n"[..],
        &mut Vec::new(),
    )?;
    assert_eq!(default.as_deref(), Some("chapter2:4"));
    let resumed = browser
        .choose_with(
            &saved,
            |_| panic!("the chapter list is already loaded"),
            &mut &b"b\nr\n"[..],
            &mut Vec::new(),
        )?
        .ok_or("missing resumed mission")?;
    let report = drive_story(&data, dir, &resumed)?;
    assert_eq!(report.mission, last);
    assert_eq!(report.kind, "TimeAttack");
    assert!(report.finish_ms.is_some());
    Ok(())
}

#[test]
#[ignore = "requires the P3563 CN client pack"]
fn story_result_line_uses_the_decision_clock() -> Result<(), String> {
    let data = std::path::PathBuf::from(std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap());
    let home = tempfile::tempdir().unwrap();
    for (mission, status) in [("chapter1:10:0", "Failed"), ("chapter_tomb:2", "Passed")] {
        let report = drive_story(&data, home.path(), mission)?;
        let decision = report.finish_ms.ok_or("missing mission decision")?;
        // Keep the actual mission report. Supply a race clock frozen one
        // update earlier, as happens when the lap commits after crossing.
        let frozen = decision - 16;
        assert_eq!(
            launch::story_result_line(&report, frozen),
            Some(format!("{status} · {decision} ms"))
        );
    }
    Ok(())
}

fn drive_story(
    data: &std::path::Path,
    home: &std::path::Path,
    selected: &str,
) -> Result<story::Report, String> {
    let cli = Cli::try_parse_from([
        "openkart",
        "run",
        "--story",
        selected,
        "--headless",
        "--story-drive",
        "--client",
        data.to_str().unwrap(),
    ])
    .unwrap();
    let Some(Command::Run { mut args, .. }) = cli.command else {
        unreachable!()
    };
    let resolved = ResolvedConfig::from_file(&home.join("config.yaml"), None)?;
    let mut request = args.request(&resolved)?;
    request.admit(&mut args, None)?;
    let records = launch::records_policy(&args, &request.ghost)?;
    let prepared = params::prepare(&resolved, data, &mut request, &mut args, None)?;
    let (race, _, _) = launch::load_race(prepared, &request, &resolved, &args, None, records)?;
    let summary = race.run_headless(24_000)?;
    assert!(matches!(summary.outcome, Outcome::Finished));
    summary.story.ok_or_else(|| "missing story report".into())
}
