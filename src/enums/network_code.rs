//! `NetworkCode` (`app/Enums/NetworkType.php` and friends).



/// Numeric result code of a network call.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NetworkCode {
    Success,
    Unauthorized,
    Error,
}

impl NetworkCode {
    pub fn as_i32(self) -> i32 {
        match self {
            Self::Success => 200,
            Self::Unauthorized => 401,
            Self::Error => 400,
        }
    }

    pub fn from_code(code: i32) -> Self {
        match code {
            200 | 201 => Self::Success,
            401 => Self::Unauthorized,
            _ => Self::Error,
        }
    }
}
