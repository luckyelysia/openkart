use super::*;

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn story_p3563_knockout_loads_named_result_music() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let (mut pack, _) = crate::RacePack::discover(data.as_ref(), crate::Region::Cn, &mut |_| {})?;
    let pursuit = pack.story_mission("chapter_tomb:3:0")?;
    let knockout = pack.story_mission("chapter_tomb:1:0")?;
    let client = pack.prepared.as_mut().unwrap();
    let (mixer, stream) = rodio::mixer::mixer(2.try_into().unwrap(), 44100.try_into().unwrap());
    let mut bank = AudioBank::default();
    for kind in [ClipKind::Win, ClipKind::Lose] {
        let placeholder = SamplesBuffer::new(stream.channels(), stream.sample_rate(), vec![0.; 2]);
        bank.clips.insert(kind, placeholder);
    }
    let mut audio = AudioEngine::headless(AudioConfig::default());
    audio.output = Some(AudioOutput::new(mixer, None, bank));
    audio.load_story_cues(client, &pursuit);
    for kind in [ClipKind::Win, ClipKind::Lose] {
        let bank = &audio.output.as_ref().unwrap().bank;
        assert_eq!(bank.clip(kind).unwrap().clone().count(), 2);
    }

    audio.load_story_cues(client, &knockout);
    assert_named_results(client, &audio)
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn story_checkpoint_banks_use_named_results() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let (mut pack, _) = crate::RacePack::discover(data.as_ref(), crate::Region::Cn, &mut |_| {})?;
    for id in ["chapter1:12:0", "chapter_nemoBlock:11:0"] {
        let mission = pack.story_mission(id)?;
        let client = pack.prepared.as_mut().unwrap();
        let audio = AudioEngine::story_test_mixer(client, &mission);
        assert_named_results(client, &audio)?;
    }
    Ok(())
}

fn assert_named_results(client: &mut Client<'_>, audio: &AudioEngine) -> Result<(), String> {
    for (kind, path) in [
        (ClipKind::Win, "sound_/bgm/main/clear.ogg"),
        (ClipKind::Lose, "sound_/bgm/main/game_lose.ogg"),
    ] {
        let expected = load_clip(client, path, &mut Vec::new()).ok_or(path)?;
        let selected = audio.output.as_ref().unwrap().bank.clip(kind).ok_or(path)?;
        assert_eq!(selected.channels(), expected.channels());
        assert_eq!(selected.sample_rate(), expected.sample_rate());
        assert!(selected.clone().eq(expected), "{path}");
    }
    Ok(())
}

impl AudioEngine {
    pub(crate) fn story_test_mixer(
        client: &mut Client<'_>,
        mission: &crate::story::Mission,
    ) -> Self {
        let (mixer, _stream) =
            rodio::mixer::mixer(2.try_into().unwrap(), 44100.try_into().unwrap());
        let mut audio = AudioEngine::headless(AudioConfig::default());
        audio.output = Some(AudioOutput::new(mixer, None, AudioBank::default()));
        audio.load_story_cues(client, mission);
        audio
    }
    pub(crate) fn story_test_music(&self) -> (Option<FinishOutcome>, bool) {
        (
            self.director.result_played,
            self.output.as_ref().unwrap().bgm.is_some(),
        )
    }
}
