//! Shared error types for the application and its fixtures.

pub type Error = Box<dyn std::error::Error + Send + Sync>;
pub type Result<T> = std::result::Result<T, Error>;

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
