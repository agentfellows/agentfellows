//! Where secrets are kept at rest.

use crate::{Error, Secret};

/// A place that holds secrets at rest and reads one by name.
///
/// The trait only reads: people put secrets in a store, with the store's
/// own tools or, for the file and the Keychain, its `put`. An application plugs in the
/// store it uses: [`crate::FileStore`] now, managed stores later.
///
/// `read` returns `impl Future + Send`, which is how a trait says "an async
/// method whose future can move between threads". An implementation can
/// write it as a plain `async fn`.
pub trait Store: Send + Sync {
    /// Reads the current value of the secret called `name`, or
    /// [`Error::NotFound`] if the store has none by that name.
    fn read(&self, name: &str) -> impl Future<Output = Result<Secret, Error>> + Send;
}

/// Whether `name` can name a secret: 1 to 255 ASCII letters, digits, `_`
/// or `-`. These are the names every store accepts, so a name works
/// whichever store holds it.
pub fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 255
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// Refuses a name that is not a secret name, as every store does before it
/// uses the name.
pub(crate) fn check_name(name: &str) -> Result<(), Error> {
    if valid_name(name) {
        Ok(())
    } else {
        Err(Error::Invalid(format!("{name:?} is not a secret name")))
    }
}

/// Refuses a name or a value a store cannot put: a value is one line,
/// without spaces at either end, and not empty.
pub(crate) fn check_put(name: &str, value: &Secret) -> Result<(), Error> {
    check_name(name)?;
    let v = value.expose();
    if v.trim().is_empty() {
        return Err(Error::Invalid(format!("{name} has no value")));
    }
    if v.contains(['\n', '\r']) || v.trim() != v {
        return Err(Error::Invalid(format!(
            "{name}'s value is one line, without spaces at either end"
        )));
    }
    Ok(())
}
