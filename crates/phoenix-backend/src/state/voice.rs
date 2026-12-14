use std::collections::HashMap;

use phoenix_model::Id;

#[derive(Default)]
pub struct VoiceSlice {
    pub mic_muted: bool,
    pub deafened: bool,
    pub voice_channel: Option<Id>,
    pub joining_voice_channel: Option<Id>,
    pub pending_voice: HashMap<Id, Id>,
    pub pending_own_voice: Option<Id>,
    pub voice_taken_elsewhere: Option<Id>,
    pub pending_entrance_sound: Option<Id>,
}
