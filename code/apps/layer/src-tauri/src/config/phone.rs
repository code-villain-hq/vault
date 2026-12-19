//! Phone access (PHONE-*): whether the way in is open, and which phones are
//! paired. Each phone's token is in the keychain (`secrets`), never here.

use code_villain_time::Timestamp;
use serde::{Deserialize, Serialize};

/// Closed at the start: open, the Mac answers on the network, and a
/// paired phone can see every terminal's output.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PhoneConfig {
    /// Phones reaching the Mac over Tailscale, from anywhere. The only way
    /// in: the server is plain HTTP, and only Tailscale encrypts it.
    pub tailscale: bool,
    /// A paired phone may type into agent panes, not only watch them.
    pub typing: bool,
    pub devices: Vec<PhoneDevice>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PhoneDevice {
    pub id: String,
    /// What the phone called itself when it paired.
    pub name: String,
    pub paired_at: Timestamp,
}
