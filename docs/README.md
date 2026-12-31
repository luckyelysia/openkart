# OpenKart documentation

**English** | [简体中文](README.zh-CN.md)

For your first race, start with [Getting started](../tutorial/getting-started.md).
To work on OpenKart, see [Architecture](architecture.md), [Development](development.md)
and the [Roadmap](roadmap.md).

## Find a task

| I want to… | Start here | Go deeper |
| --- | --- | --- |
| Choose a lesson or resume a mission | [Terminal menu](cli/reference.md#terminal-menu) | [Local progress](cli/reference.md#local-course-progress) · [Player guide (中文)](player-journeys.zh-CN.md) |
| Launch a race or automate it | [CLI workflows](cli/reference.md) | [Command and flag reference](cli/commands.md) |
| Use OpenKart with an agent | [Install the skill](cli/reference.md#agent-skill) | Run `openkart skills get --topic index` to find a workflow for your build |
| Save controls or a driver | [Configuration](../tutorial/configuration.md) | [Player profiles](../tutorial/player-profiles.md) |
| Understand a race | [Driving eras](gameplay/driving-eras.md) · [Equipment](gameplay/race-equipment.md) | [Story missions](gameplay/story.md) · [P872 stock](gameplay/p872-stock.md) · Items (中文) |
| Build or load a static pack | [Content v1](content-v1/README.md) | [Authoring](content-v1/authoring.md) · [Example](content-v1/example.md) |
| Integrate another program | [Public interfaces](integration/public-api.md) | [Session events and input](integration/session.md) · [GPU preview](integration/preview.md) · [Viewers](integration/viewers.md) |
| Train an agent | [RL environment](integration/rl-env.md) | [Compatibility checks](testing/compatibility.md) |
| Host a room | [Direct multiplayer](../crates/direct/README.md) | [Shared world design](engine/multiplayer.md) |

## Investigate implementation and tests

- **Race logic.** The implementation notes in Chinese cover driving and AI,
  [items](engine/item-authority.md), story,
  course rules and [architecture milestones](engine/architecture-stabilization.zh-CN.md).
- **Desktop.** Follow race entry and recovery through
  HUD and finish. See the classic portrait,
  [timing procedure](desktop/desktop-timing.md) and [Metal measurements (中文)](desktop/desktop-metal.zh-CN.md).
- **Validation.** Start with [race regressions](development.md#race-regressions) or the
  [track sweep](testing/track-sweep.md). Vehicle-specific notes in Chinese cover
  [parameter wiring](testing/parameter-wiring-guards.zh-CN.md) and pack coverage.

## Historical records

Use these for migration or when tracing a retired implementation. Check current
behavior against the command reference and tests for your build.

[Version 5 alpha migration](archive/v5-alpha.md) · AI fleet retirement (中文) ·
Item service audit (中文) · Archived cases (中文)
