pub const REPLAY_SIZE: usize = 0xD542C;
pub const INFO_OFFSET: usize = 8;
pub const REPLAY_OFFSET: usize = 0x2C0;
pub const INFO_SIZE: usize = REPLAY_OFFSET - INFO_OFFSET;
pub const LOAD_SIZE: usize = REPLAY_OFFSET + REPLAY_SIZE;
pub const RUN_OFFSET: usize = 0x252C;
pub const MAX_RUNS: usize = 36_000;
pub const TEAMS: usize = 2;
pub const MEMBERS: usize = 3;
pub const SLOT_SIZE: usize = 0x18;
pub const TEAM_SIZE: usize = MEMBERS * SLOT_SIZE;

pub mod index {
    pub const FIRST_SLOT: usize = 0x10;
    pub const SLOTS: usize = 100;
    pub const SIZE: usize = super::INFO_SIZE * SLOTS + 0x50;
    pub const ACCOUNT: usize = 8;
    pub const PROFILE: usize = ACCOUNT + 24;
    pub const PROFILE_SIZE: usize = 52;
    pub const PLAYER_STRIDE: usize = 0xE8;
    pub const CHARACTER: usize = 0xE8;
    pub const SAVED_AT: usize = 0x1E8;
    pub const VERSION: usize = 0x258;
}

pub mod saved {
    pub const STAGE: usize = 1;
    pub const FIELD_04: usize = 4;
    pub const PLAYERS: usize = 0x10;
    pub const VERSION: usize = 0xA0;
    pub const EMPTY: u8 = 0x3F;
    pub const CHARACTER: usize = 0;
    pub const COLOR: usize = 1;
    pub const EXTRA: usize = 4;
    pub const FLAG: usize = 6;
    pub const LAST: usize = 8;
}

pub mod request {
    pub const SIZE: usize = 0x200;
    pub const KIND: usize = 8;
    pub const REPLAY_KIND: i32 = 0x25;
    pub const PLAYERS: usize = 0x0C;
    pub const FIELD_9C: usize = 0x9C;
    pub const STAGE: usize = 0xA0;
    pub const MODE: usize = 0xB8;
    pub const CLEAR: std::ops::Range<usize> = 0xC0..0xC8;
    pub const CHARACTER: usize = 0;
    pub const COLOR: usize = 4;
    pub const RESERVED: usize = 8;
    pub const EXTRA: usize = 0x0C;
    pub const FLAG: usize = 0x10;
    pub const LAST: usize = 0x14;
}
const _: () = {
    assert!(request::PLAYERS + TEAMS * TEAM_SIZE == request::FIELD_9C);
    assert!(saved::PLAYERS + TEAMS * TEAM_SIZE == saved::VERSION);
    assert!(RUN_OFFSET + 6 * MAX_RUNS * 4 == REPLAY_SIZE);
};
