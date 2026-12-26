use super::{Attack::*, Exercise::*, Rider::*, *};

#[test]
fn pickup_needs_a_local_grant_then_a_finish() {
    let mut s = Script::new(Pickup);
    for other in [Partner, Rival] {
        s.item(other, Item::Booster, Outcome::Pickup(0));
    }
    s.item(Local, Item::Booster, Outcome::Cast);
    s.hit(Local, Item::Booster);
    assert_eq!(s.enter(Local, "booster"), None);
    assert_eq!(s.verdict(true, 9999, 10000, false), Some(false));

    // The cube configuration selects the prize. The callback checks only
    // the type of receipt and the rider, independently of the prize.
    for item in [Item::Booster, Item::Shield] {
        let mut s = Script::new(Pickup);
        s.item(Local, item, Outcome::Pickup(0));
        assert_eq!(s.verdict(false, 10000, 10000, false), None);
        deadlines(&s, true, 10000);
    }
}

#[test]
fn escape_separates_route_and_hit() {
    let mut hit_only = Script::new(Escape);
    assert_eq!(
        hit_only.item(Local, Item::WaterBomb, Outcome::Hit),
        Some("좌우연타")
    );
    let mut wave_only = Script::new(Escape);
    assert_eq!(wave_only.enter(Local, "waterbomb"), Some(Wave));
    let mut s = Script::new(Escape);
    assert_eq!(s.enter(Local, "waterfly"), None);
    assert_eq!(s.enter(Local, "waterbomb"), Some(Wave));
    assert_eq!(s.enter(Local, "waterbomb"), None);
    assert_eq!(s.hit(Rival, Item::WaterFly), Some("좌우연타"));
    s.goal(Partner, 0);
    for incomplete in [hit_only, wave_only, s] {
        for ms in [14999, 15000, 15001] {
            assert_eq!(incomplete.verdict(true, ms, 15000, false), Some(false));
            assert_eq!(
                incomplete.verdict(false, ms, 15000, false),
                (ms > 15000).then_some(false)
            );
        }
    }

    let mut s = Script::new(Escape);
    assert_eq!(s.enter(Rival, "waterbomb"), Some(Wave));
    assert_eq!(s.enter(Rival, "waterfly"), Some(Fly));
    assert_eq!(Fly.prompt(Escape), None);
    assert_eq!(s.enter(Local, "waterfly"), None);
    for ms in [14999, 15000, 15001] {
        assert_eq!(
            s.verdict(false, ms, 15000, false),
            (ms > 15000).then_some(false)
        );
    }
    deadlines(&s, true, 15000);
    deadlines(&s, true, 13900);
}

fn deadlines(s: &Script, finished: bool, limit: u32) {
    for elapsed in [limit - 1, limit, limit + 1] {
        assert_eq!(
            s.verdict(finished, elapsed, limit, false),
            Some(elapsed <= limit)
        );
        assert_eq!(s.verdict(finished, elapsed, limit, true), Some(false));
    }
}

#[test]
fn shield_needs_its_own_hit_even_after_the_prompt() {
    let mut s = Script::new(Shield);
    assert_eq!(s.enter(Rival, "waterfly"), None);
    assert_eq!(s.enter(Local, "waterfly"), Some(Fly));
    assert_eq!(s.enter(Local, "waterfly"), None);
    s.hit(Rival, Item::Shield);
    s.hit(Local, Item::WaterFly);
    s.item(Local, Item::Shield, Outcome::Cast);
    s.item(Local, Item::WaterFly, Outcome::Blocked);
    assert_eq!(s.verdict(true, 8000, 8000, false), Some(false));
    assert_eq!(s.verdict(true, 9999, 10000, false), Some(false));

    // The hit callback itself has no route prerequisite.
    let mut s = Script::new(Shield);
    s.hit(Local, Item::Shield);
    assert_eq!(s.verdict(false, 9999, 10000, false), None);
    deadlines(&s, true, 10000);
    deadlines(&s, true, 8000);
    deadlines(&s, true, 15000);
}

#[test]
fn team_prompts_never_write_the_finish_flags() {
    let mut s = Script::new(Team);
    for rider in [Local, Rival] {
        assert_eq!(s.enter(rider, "swaterbomb"), None);
        assert_eq!(s.enter(rider, "ufo"), None);
    }
    assert_eq!(s.enter(Partner, "swaterbomb"), Some(TimedBomb));
    assert_eq!(s.enter(Partner, "ufo"), Some(Ufo));
    s.goal(Partner, 1);
    s.goal(Local, 0);
    assert_eq!(s.verdict(false, 22000, 22000, false), None);
    assert_eq!(s.verdict(true, 22000, 22000, false), Some(false));
    let mut s = Script::new(Team);
    s.goal(Partner, 0);
    deadlines(&s, false, 22000);
    s.goal(Rival, 1);
    assert_eq!(s.verdict(false, 22000, 22000, false), Some(false));
}

#[test]
fn team_contract_vectors_t1_t8() {
    // Generic contract-model checks only; these do not prove native timing.
    // Protection boundaries and same-tick delivery order remain UNKNOWN.

    // T1: local and rival route events do not emit partner attacks.
    let mut s = Script::new(Team);
    for rider in [Local, Rival] {
        assert_eq!(s.enter(rider, "swaterbomb"), None);
        assert_eq!(s.enter(rider, "ufo"), None);
    }
    assert!(!s.partner_first && !s.rival_finished);

    // T2: the partner route requests both prompts in authored order;
    // prompts alone do not write the objective or finish flags.
    assert_eq!(Exercise::Team.route(), &[(4, "swaterbomb"), (12, "ufo")]);
    assert_eq!(s.enter(Partner, "swaterbomb"), Some(TimedBomb));
    assert_eq!(TimedBomb.prompt(Team), Some("아이템_날개"));
    assert_eq!(s.enter(Partner, "ufo"), Some(Ufo));
    assert_eq!(Ufo.prompt(Team), Some("아이템_우주선날림"));
    assert!(!s.objective && !s.partner_first && !s.rival_finished);

    // T3: callbacks dispatch independently; reversing callbacks does not
    // establish or test a native route lock.
    let mut reversed = Script::new(Team);
    assert_eq!(reversed.enter(Partner, "ufo"), Some(Ufo));
    assert_eq!(reversed.enter(Partner, "swaterbomb"), Some(TimedBomb));
    assert!(!reversed.objective && !reversed.partner_first);

    // T4: a nonzero partner rank writes neither W nor F.
    let mut s = Script::new(Team);
    s.goal(Partner, 1);
    assert!(!s.partner_first && !s.rival_finished);
    assert_eq!(s.verdict(false, 22000, 22000, false), None);

    // T5: partner rank zero writes W and can pass before local G.
    let mut s = Script::new(Team);
    s.goal(Partner, 0);
    assert!(s.partner_first);
    assert_eq!(s.verdict(false, 22000, 22000, false), Some(true));

    // T6: the generic rival goal contract sets F and fails; this model does
    // not distinguish the two opponent identities present in a four-car race.
    let mut s = Script::new(Team);
    s.goal(Rival, 0);
    assert!(s.rival_finished);
    assert_eq!(s.verdict(false, 22000, 22000, false), Some(false));

    // T7: local G without W fails.
    let s = Script::new(Team);
    assert_eq!(s.verdict(true, 22000, 22000, false), Some(false));

    // T8: both flags exist before one adjudication; F overrides W.
    let mut s = Script::new(Team);
    s.goal(Partner, 0);
    s.goal(Rival, 1);
    assert!(s.partner_first && s.rival_finished);
    assert_eq!(s.verdict(false, 22000, 22000, false), Some(false));

    // Deadline overflow overrides W, including one millisecond over.
    let mut s = Script::new(Team);
    s.goal(Partner, 0);
    assert_eq!(s.verdict(false, 22001, 22000, false), Some(false));
}

#[test]
fn initial_booster_requires_local_consumption() {
    let mut s = Script::new(Booster);
    s.item(Rival, Item::Booster, Outcome::Cast);
    s.item(Local, Item::Booster, Outcome::Pickup(0));
    s.item(Local, Item::Booster, Outcome::Miss);
    s.item(Local, Item::Shield, Outcome::Cast);
    assert_eq!(s.verdict(true, 10000, 10000, false), Some(false));
    s.item(Local, Item::Booster, Outcome::Cast);
    assert_eq!(s.verdict(false, 10000, 10000, false), None);
    deadlines(&s, true, 10000);
}
