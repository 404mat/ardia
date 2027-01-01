use app::acted_full_screen::joined_behavior;

const MANAGED: usize = 1 << 2;
const TRANSIENT: usize = 1 << 3;
const FULL_SCREEN_PRIMARY: usize = 1 << 7;
const FULL_SCREEN_NONE: usize = 1 << 9;

#[test]
fn a_floating_little_ardia_stays_in_mission_control() {
    for before in [0, TRANSIENT, FULL_SCREEN_PRIMARY | FULL_SCREEN_NONE] {
        assert_eq!(
            joined_behavior(before) & (MANAGED | TRANSIENT),
            MANAGED,
            "a window above the normal level is transient, and hidden by Mission Control, unless it is marked managed (from {before:#x})"
        );
    }
}
