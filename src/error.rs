//! Shared error types for the application and its fixtures.

pub type Error = Box<dyn std::error::Error + Send + Sync>;
pub type Result<T> = std::result::Result<T, Error>;

/// Turn a missing fixture value into an error with a readable message.
pub trait Context<T> {
    fn context(self, message: &'static str) -> Result<T>;
    fn with_context(self, message: impl FnOnce() -> String) -> Result<T>;
}

impl<T> Context<T> for Option<T> {
    fn context(self, message: &'static str) -> Result<T> {
        self.ok_or_else(|| message.into())
    }

    fn with_context(self, message: impl FnOnce() -> String) -> Result<T> {
        self.ok_or_else(|| message().into())
    }
}

#[macro_export]
macro_rules! bail {
    ($error:expr $(,)?) => {
        return Err($crate::error::Error::from($error))
    };
    ($format:literal, $($arg:tt)+) => {
        $crate::bail!(format!($format, $($arg)+))
    };
}

#[macro_export]
macro_rules! ensure {
    ($condition:expr $(,)?) => {
        $crate::ensure!(
            $condition,
            "Condition failed: `{}`",
            stringify!($condition)
        )
    };
    ($condition:expr, $($error:tt)+) => {
        if !$condition {
            $crate::bail!($($error)+);
        }
    };
}
