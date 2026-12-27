//! Who may watch this Mac without SSH, and the code that lets one more computer in. The `spo2` helper
//! keeps both, and this is what it last said.

use std::collections::BTreeSet;

use serde::Deserialize;

#[derive(Clone, Default, PartialEq, Eq)]
pub enum Code {
    #[default]
    None,
    Making,
    /// Whoever has the code can pair, so it's kept nowhere else and can't be printed with `Debug`.
    Ready { code: String, expires: u64 },
    /// By the computer with this name.
    Used(String),
    Expired,
    Failed(String),
}

#[derive(Clone, Default)]
pub struct Access {
    pub code: Code,
    /// A computer that paired twice is listed once, as removing goes by name.
    pub clients: BTreeSet<String>,
}

/// What `spo2 pair --json` and `spo2 pair list --json` say. Times are seconds since 1970.
#[derive(Deserialize)]
#[serde(untagged)]
pub enum Said {
    Made { code: String, expires: u64 },
    /// With the latest client last, and when the code under way expires, or did. Using it leaves none.
    Listed { clients: Vec<String>, expires: Option<u64> },
}

impl Access {
    pub fn hear(&mut self, said: Result<Said, String>, now: u64) {
        match said {
            Ok(Said::Made { code, expires }) => self.code = Code::Ready { code, expires },
            Ok(Said::Listed { clients, expires: under_way }) => {
                if let Code::Ready { expires, .. } = self.code
                    && (under_way != Some(expires) || now >= expires)
                {
                    self.code = match clients.last() {
                        Some(name) if under_way.is_none() => Code::Used(name.clone()),
                        _ => Code::Expired,
                    };
                }
                self.clients = clients.into_iter().collect();
            }
            Err(why) => self.code = Code::Failed(why),
        }
    }
}
