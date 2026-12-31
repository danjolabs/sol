//! Which Sol a build is. The production Sol and a development one share
//! nothing named here, so both can be installed and running at once.

/// Whether this is the Sol that gets installed: `SOL_PRODUCTION` was set when
/// it was built, which only the release script does. A build is a development
/// one by default, so that a forgotten variable can't touch the user's data.
pub const PRODUCTION: bool = option_env!("SOL_PRODUCTION").is_some();

/// What the user sees, and the name of the sign-in entry.
pub const NAME: &str = if PRODUCTION { "Sol" } else { "Sol Dev" };

/// The data folder's name under `%APPDATA%`.
pub const DATA_FOLDER: &str = if PRODUCTION { "sol" } else { "sol-dev" };

/// The URL scheme: `sol://panel/left/toggle`.
pub const SCHEME: &str = if PRODUCTION { "sol" } else { "sol-dev" };

/// The control pipe.
pub const PIPE_NAME: &str = if PRODUCTION {
    r"\\.\pipe\sol-control"
} else {
    r"\\.\pipe\sol-dev-control"
};

/// The application id of its windows and its notifications.
pub const APP_ID: &str = if PRODUCTION {
    "danjolabs-sol"
} else {
    "danjolabs-sol-dev"
};
