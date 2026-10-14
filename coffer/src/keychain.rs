//! The macOS Keychain store: secrets kept by the operating system,
//! encrypted at rest and readable only by the program that wrote them
//! (ADR 0005).

use security_framework::base::Error as KeychainError;
use security_framework::item::{ItemClass, ItemSearchOptions, Limit};
use security_framework::passwords;

use crate::{Error, Secret, Store, valid_name};

/// The Keychain's code for "no such item".
const NOT_FOUND: i32 = -25300;

/// Secrets in the macOS login Keychain, as generic passwords: the service
/// is the store's (one per application, such as `com.example.support-desk`)
/// and the account is the secret's name.
///
/// The Keychain encrypts its items at rest and locks them when the user is
/// logged out. Each item lists the programs that may read it without
/// asking, and the program that writes an item is on its list; any other
/// program that asks makes macOS ask the user first. That is why this
/// store can also [`KeychainStore::put`] a secret: written by any other
/// tool, the item would list that tool, not the application (ADR 0005).
///
/// macOS knows a program by its code signature. A program that is signed
/// with a developer identity keeps access across updates; one that is not,
/// such as a debug build, is a new program after every build, and macOS
/// asks the user again.
///
/// Values are not cached: every read asks the Keychain. macOS only.
pub struct KeychainStore {
    service: String,
}

impl KeychainStore {
    pub fn new(service: impl Into<String>) -> KeychainStore {
        KeychainStore {
            service: service.into(),
        }
    }

    pub fn service(&self) -> &str {
        &self.service
    }

    /// Puts a secret in the Keychain, replacing its value if it is there.
    /// For the application's own way of taking a secret from a person,
    /// such as a settings form; agents never reach it.
    pub async fn put(&self, name: &str, value: &Secret) -> Result<(), Error> {
        check(name)?;
        if value.expose().is_empty() {
            return Err(Error::Invalid(format!("{name} has no value")));
        }
        let (service, account) = (self.service.clone(), name.to_string());
        // Copied into a Secret of its own, so the copy moved to the blocking
        // thread is overwritten when dropped too.
        let value = Secret::new(value.expose());
        blocking(move || {
            passwords::set_generic_password(&service, &account, value.expose().as_bytes())
        })
        .await
        .map_err(|e| keychain_error(name, e))
    }

    /// Removes a secret. Removing one that is not there is not an error.
    pub async fn remove(&self, name: &str) -> Result<(), Error> {
        check(name)?;
        let (service, account) = (self.service.clone(), name.to_string());
        match blocking(move || passwords::delete_generic_password(&service, &account)).await {
            Ok(()) => Ok(()),
            Err(e) if e.code() == NOT_FOUND => Ok(()),
            Err(e) => Err(keychain_error(name, e)),
        }
    }

    /// The names of the secrets under the store's service, never their
    /// values, sorted. Use it at start, to check the Keychain can be read.
    pub async fn names(&self) -> Result<Vec<String>, Error> {
        let service = self.service.clone();
        // Core Foundation values cannot leave the thread that made them, so
        // the results become plain names there.
        let found = blocking(move || {
            let results = ItemSearchOptions::new()
                .class(ItemClass::generic_password())
                .service(&service)
                .load_attributes(true)
                .limit(Limit::All)
                .search()?;
            // Only the attributes were asked for, never the data: "acct" is
            // the account, the secret's name.
            Ok(results
                .iter()
                .filter_map(|r| r.simplify_dict())
                .filter_map(|attributes| attributes.get("acct").cloned())
                .collect::<Vec<String>>())
        })
        .await;
        let mut names = match found {
            Ok(names) => names,
            Err(e) if e.code() == NOT_FOUND => return Ok(Vec::new()),
            Err(e) => return Err(Error::Store(format!("Keychain: {e}"))),
        };
        names.sort();
        Ok(names)
    }
}

impl Store for KeychainStore {
    async fn read(&self, name: &str) -> Result<Secret, Error> {
        check(name)?;
        let (service, account) = (self.service.clone(), name.to_string());
        let bytes =
            match blocking(move || passwords::get_generic_password(&service, &account)).await {
                Ok(bytes) => bytes,
                Err(e) if e.code() == NOT_FOUND => return Err(Error::NotFound(name.to_string())),
                Err(e) => return Err(keychain_error(name, e)),
            };
        let value = String::from_utf8(bytes).map_err(|e| {
            // The bytes are the secret: overwrite them before they are freed.
            let mut bytes = e.into_bytes();
            bytes.fill(0);
            Error::Store(format!("{name} is not text"))
        })?;
        Ok(Secret::new(value))
    }
}

fn check(name: &str) -> Result<(), Error> {
    if valid_name(name) {
        Ok(())
    } else {
        Err(Error::Invalid(format!("{name:?} is not a secret name")))
    }
}

/// The Keychain's error as ours. Its message names the failure, such as
/// "User interaction is not allowed", never a value.
fn keychain_error(name: &str, e: KeychainError) -> Error {
    Error::Store(format!("Keychain, {name}: {e}"))
}

/// Runs a Keychain call on a thread where blocking is allowed: it may wait
/// for the user to answer macOS's prompt.
async fn blocking<T, F>(f: F) -> Result<T, KeychainError>
where
    F: FnOnce() -> Result<T, KeychainError> + Send + 'static,
    T: Send + 'static,
{
    tokio::task::spawn_blocking(f)
        .await
        .unwrap_or_else(|_| Err(KeychainError::from_code(-25291)))
}
