# Story missions

To pick a mission in the terminal, run `openkart run --story play` with a
configured pack. Press `b` to return to the chapter list or `q` to quit.
Use `openkart run --story resume` to restart the last saved mission from
its beginning. See [local progress](../cli/reference.md#local-course-progress)
if you switched players or packs.

## Inspect a mission before launching

For a local P3563 pack, replace the path below and use the IDs returned
by your pack. These queries leave the race window closed.

```sh
openkart run --client "/path/to/Data" --story list
openkart run --client "/path/to/Data" --story list:Castle_Episode1
openkart run --client "/path/to/Data" --story list:Castle_Episode1:5
```

Copy each row’s `querySelector` into the next query. A `defined` step lists
difficulty levels, but its track assets may still be missing. Steps marked
`requires_multiplayer` cannot be driven alone.

To **start a race**, pass the chosen level’s `launchSelector` without the
`list:` prefix. Omitting the last number selects level 0. For example,
if your pack lists this selector, run

```sh
openkart run --client "/path/to/Data" --story Castle_Episode1:5:0
```

The mission selects the track, laps and any required kart or character. The window title shows the goal. The desktop HUD shows the remaining time, pursuit distance, collision allowance and checkpoint feedback when applicable. Drive through a box and press the boost key to use the first item. A loadout such as `{"balloonId":1}` can be supplied with `--race-equipment loadout.json`. Story runs use separate results and leave time-trial records untouched.

## Testing

The terminal picker prints the selected command to stderr and runs one step.
The regression script starts its own headless races and leaves progress unchanged.
The final report is printed to stdout. Story recordings supply the movement of opponents in Shadow, Tracing, Escape and KnockOut missions. These opponents use normal driver materials. Time-trial ghosts retain their translucent appearance.

```sh
cargo build -p openkart-cli
python3 tools/check-story.py target/debug/openkart /path/to/Data
python3 tools/check-story.py target/debug/openkart /path/to/Data --scripted
target/debug/openkart run --client /path/to/Data --story audit
printf 'chapter1:3:0\nchapter2:2:0\n' | target/debug/openkart run --client /path/to/Data --story sweep --headless --ticks 225
```

The test exercises 13 families with idle input and automated driving. It validates idle failures, checks the consistency of observed outcomes and requires a two-lap win by direct mission ID on chapter_NewMoonhill step 1. A pilot loss or unfinished run is reported separately from assertion failures. Use `--all` to also attempt every driving entry, including unresolved assets. This check returns a nonzero exit status for any failed start. Multiplayer counters have no driving scene.

Use `--scripted` for the Rust integration tests. They load the pack, start a native headless session, then feed simulated vehicle observations to the same mission update used by the desktop runner. A test controls position, lap, crossing time, speed and use of items. It checks both the verdict and its reason. There is no in-game override. The sample includes both AI variants, the previous losses and checkpoint regressions.

With `--scripted --all`, all resolved driving missions are tested. The seven scenarios with missing course assets are exercised separately on a test course and labeled RULE_ONLY. These results do not count as starts on their authored tracks. Missing assets still cause the full audit to exit nonzero. The original tracks must be present in the client pack for regular play.

The audit only inspects references. A successful start does not verify all gameplay conditions. See implementation notes for assumptions and gaps.
