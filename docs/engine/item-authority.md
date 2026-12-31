# Item authority and driver actions

中文完整说明 · [Match agreement](multiplayer.md#match-agreement)

Item revision 51 separates use and swap in ordinary P3563 individual and
team rooms. Ctrl checks the manual dual boost window even with an empty
slot. A new press releases any existing aim before checking the front slot.
Holding swap cannot prolong aim. Ordinary rockets track the first eligible
candidate on press. Later samples keep the current target on equal scores.
Each available box gets a separate contact check in the same step.

Item revision 50 changed the start window in ordinary P3563 individual
and team item rooms. Pressing Forward can trigger a start boost. Releasing
it cannot start or restart that boost. All rooms with item rules use the
same revision, including rooms whose start behavior is unchanged.

Item revision 49 separates driver requests from projectile sounds in ordinary
P3563 CN individual and team item races. Using Water Fly (4) requests throw
motion 15 even when there is no target. Using Time Bomb (13) also requests
one throw. When a fly converts to a timer on another kart, that kart gets the
timer and its sound without a throw.

The [item clock](../../crates/rules/src/race_items/tick.rs) records each use
once. Reliable baselines carry `ItemView.driver_actions` in increasing serial
order. Each entry has a simulation time in milliseconds, the original grid
slot, the item and a `Throw` request. The history covers 250 ms inclusive,
up to 128 entries for eight seats at 16 ms per step. It rolls back with the
simulation and stays outside the gameplay checksum and sound history.

The [display](../../crates/race-host/src/item_media/visuals.rs) consumes each
request once per race and slot. Changing spectator focus or restoring the
display keeps that cursor. A fresh race clears it. An empty list means no
throw for these two items. Other items and modes keep their cue dispatch.
Paired missiles share one driver motion and keep a sound per projectile.

In ordinary P3563 individual and team item rooms, both the sender and the
target hear the launch sound at release. The target still gets the approach
HUD prompt. The [audio bindings](../../crates/race-host/src/item_media/audio.rs)
do not reuse the launch clip for that warning. This applies to `waterFly`,
`snowWaterFly`, `infectedWaterFly`, `waterbombFly`, `honeyBee`, `rocket`,
`goldRocket`, `candyRocket`, `dinoEggRocket` and `foxTailRocket`.

Spectators hear launch and hit sounds for the selected kart. They skip
aiming, range, lock, misfire and approach cues. Live spectator audio still needs a listening test.

For a cold reconnect, the desktop client stores the race ID and the last
consumed action serial for each original grid slot beside the invitation.
The client appends `.openkart-<server fingerprint>-<seat>.actions` to the
full invitation filename. Seat zero is the spectator. The client appends
`.sounds` to that cursor filename for the separate item sound history.
After validating the first baseline, the client restores a sound serial
only if it occurs in that race's baseline. Unseen cues within 250 ms
still play, including those in the first update.

Both files survive ticket rotation and contain no ticket or gameplay
state. Only regular cursor files up to 512 bytes are accepted. Keep both
files with the invitation when moving a live session to another directory.
