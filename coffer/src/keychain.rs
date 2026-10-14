//! The macOS Keychain store: secrets kept by the operating system,
//! encrypted at rest and readable only by the program that wrote them
//! (ADR 0005), one item per secret or all in one item (ADR 0006).

use security_framework::base::Error as KeychainError;
use security_framework::item::{ItemClass, ItemSearchOptions, Limit};
use security_framework::passwords;
use tokio::sync::Mutex;

use crate::{Error, Secret, Store, valid_name};

/// The Keychain's code for "no such item".
const NOT_FOUND: i32 = -25300;

/// The account of the one item a bundled store keeps.
const BUNDLE: &str = "agent-coffer-bundle";

/// How the secrets are laid out in the Keychain.
enum Layout {
    /// One item per secret, its name as the account.
    ItemPerSecret,
    /// Every secret in one item, as `name = value` lines (ADR 0006).
    Bundle,
}

/// Secrets in the macOS login Keychain, as generic passwords under the
/// store's service (one per application, such as
/// `com.example.support-desk`).
///
/// The Keychain encrypts its items at rest and locks them when the user is
/// logged out. Each item lists the programs that may read it without
/// asking, and the program that writes an item is on its list; any other
/// program that asks makes macOS ask the user first. That is why this
/// store can also [`KeychainStore::put`] a secret: written by any other
/// tool, the item would list that tool, not the application (ADR 0005).
///
/// macOS knows a program by its code signature. One signed with an Apple
/// developer identity keeps access across updates. Any other, such as a
/// debug build, is known by the exact build, so after a rebuild that
/// changes it macOS asks again, once per item. [`KeychainStore::bundled`]
/// keeps every secret in one item, so it asks once however many secrets
/// there are (ADR 0006).
///
/// Values are not cached: every read asks the Keychain. macOS only.
pub struct KeychainStore {
    service: String,
    layout: Layout,
    // A bundle is read, changed and written back whole; the lock keeps two
    // changes at once in this program from losing one.
    writing: Mutex<()>,
}

impl KeychainStore {
    /// One Keychain item per secret, the secret's name as its account.
    pub fn new(service: impl Into<String>) -> KeychainStore {
        KeychainStore {
            service: service.into(),
            layout: Layout::ItemPerSecret,
            writing: Mutex::new(()),
        }
    }

    /// Every secret in one Keychain item under `service`: macOS asks about
    /// one item, not one per secret (ADR 0006).
    pub fn bundled(service: impl Into<String>) -> KeychainStore {
        KeychainStore {
            layout: Layout::Bundle,
            ..KeychainStore::new(service)
        }
    }

    pub fn service(&self) -> &str {
        &self.service
    }

    pub fn is_bundled(&self) -> bool {
        matches!(self.layout, Layout::Bundle)
    }

    /// Puts a secret in the Keychain, replacing its value if it is there.
    /// For the application's own way of taking a secret from a person,
    /// such as a settings form; agents never reach it. A value is one line,
    /// without spaces at either end.
    pub async fn put(&self, name: &str, value: &Secret) -> Result<(), Error> {
        check(name)?;
        let v = value.expose();
        if v.trim().is_empty() {
            return Err(Error::Invalid(format!("{name} has no value")));
        }
        if v.contains(['\n', '\r']) || v.trim() != v {
            return Err(Error::Invalid(format!(
                "{name}'s value is one line, without spaces at either end"
            )));
        }
        match self.layout {
            Layout::ItemPerSecret => self.write_item(name, value).await,
            Layout::Bundle => {
                let _guard = self.writing.lock().await;
                let mut entries = self.load_bundle().await?;
                let value = Secret::new(value.expose());
                match entries.iter_mut().find(|(n, _)| n == name) {
                    Some(entry) => entry.1 = value,
                    None => entries.push((name.to_string(), value)),
                }
                self.save_bundle(&entries).await
            }
        }
    }

    /// Removes a secret. Removing one that is not there is not an error.
    pub async fn remove(&self, name: &str) -> Result<(), Error> {
        check(name)?;
        match self.layout {
            Layout::ItemPerSecret => self.remove_item(name).await,
            Layout::Bundle => {
                let _guard = self.writing.lock().await;
                let mut entries = self.load_bundle().await?;
                entries.retain(|(n, _)| n != name);
                if entries.is_empty() {
                    self.remove_item(BUNDLE).await
                } else {
                    self.save_bundle(&entries).await
                }
            }
        }
    }

    /// The names of the secrets it holds, never their values, sorted. Use
    /// it at start, to check the Keychain can be read. A bundled store
    /// reads its item for this, so macOS may ask then.
    pub async fn names(&self) -> Result<Vec<String>, Error> {
        let mut names = match self.layout {
            Layout::ItemPerSecret => self.item_accounts().await?,
            Layout::Bundle => self
                .load_bundle()
                .await?
                .into_iter()
                .map(|(n, _)| n)
                .collect(),
        };
        names.sort();
        Ok(names)
    }

    /// Moves every secret kept one item per secret under this store's
    /// service into its bundle, then removes those items: for a store that
    /// was not bundled before (ADR 0006). macOS asks once per item moved,
    /// the last time it does. Answers the names moved, never a value.
    pub async fn bundle_items(&self) -> Result<Vec<String>, Error> {
        if !self.is_bundled() {
            return Err(Error::Invalid("this store is not bundled".into()));
        }
        let _guard = self.writing.lock().await;
        let mut entries = self.load_bundle().await?;
        let accounts: Vec<String> = self
            .item_accounts()
            .await?
            .into_iter()
            .filter(|a| a != BUNDLE)
            .collect();
        for name in &accounts {
            let value = self.read_item(name).await?;
            match entries.iter_mut().find(|(n, _)| n == name) {
                Some(entry) => entry.1 = value,
                None => entries.push((name.clone(), value)),
            }
        }
        if !accounts.is_empty() {
            self.save_bundle(&entries).await?;
            for name in &accounts {
                self.remove_item(name).await?;
            }
        }
        Ok(accounts)
    }

    /// The bundle's entries, or none when it has no item yet.
    async fn load_bundle(&self) -> Result<Vec<(String, Secret)>, Error> {
        match self.read_item(BUNDLE).await {
            Ok(text) => crate::file::parse(text.expose(), "Keychain bundle"),
            Err(Error::NotFound(_)) => Ok(Vec::new()),
            Err(e) => Err(e),
        }
    }

    async fn save_bundle(&self, entries: &[(String, Secret)]) -> Result<(), Error> {
        let mut text = String::new();
        for (name, value) in entries {
            text.push_str(name);
            text.push_str(" = ");
            text.push_str(value.expose());
            text.push('\n');
        }
        // Held as a Secret, so the text is overwritten when dropped.
        self.write_item(BUNDLE, &Secret::new(text)).await
    }

    async fn read_item(&self, account: &str) -> Result<Secret, Error> {
        let (service, acct) = (self.service.clone(), account.to_string());
        let bytes = match blocking(move || passwords::get_generic_password(&service, &acct)).await {
            Ok(bytes) => bytes,
            Err(e) if e.code() == NOT_FOUND => return Err(Error::NotFound(account.to_string())),
            Err(e) => return Err(keychain_error(account, e)),
        };
        let value = String::from_utf8(bytes).map_err(|e| {
            // The bytes are the secret: overwrite them before they are freed.
            let mut bytes = e.into_bytes();
            bytes.fill(0);
            Error::Store(format!("{account} is not text"))
        })?;
        Ok(Secret::new(value))
    }

    async fn write_item(&self, account: &str, value: &Secret) -> Result<(), Error> {
        let (service, acct) = (self.service.clone(), account.to_string());
        // Copied into a Secret of its own, so the copy moved to the blocking
        // thread is overwritten when dropped too.
        let value = Secret::new(value.expose());
        blocking(move || {
            passwords::set_generic_password(&service, &acct, value.expose().as_bytes())
        })
        .await
        .map_err(|e| keychain_error(account, e))
    }

    async fn remove_item(&self, account: &str) -> Result<(), Error> {
        let (service, acct) = (self.service.clone(), account.to_string());
        match blocking(move || passwords::delete_generic_password(&service, &acct)).await {
            Ok(()) => Ok(()),
            Err(e) if e.code() == NOT_FOUND => Ok(()),
            Err(e) => Err(keychain_error(account, e)),
        }
    }

    /// The accounts of the items under the service: attributes only, never
    /// the data, so macOS does not ask.
    async fn item_accounts(&self) -> Result<Vec<String>, Error> {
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
            // "acct" is the account.
            Ok(results
                .iter()
                .filter_map(|r| r.simplify_dict())
                .filter_map(|attributes| attributes.get("acct").cloned())
                .collect::<Vec<String>>())
        })
        .await;
        match found {
            Ok(names) => Ok(names),
            Err(e) if e.code() == NOT_FOUND => Ok(Vec::new()),
            Err(e) => Err(Error::Store(format!("Keychain: {e}"))),
        }
    }
}

impl Store for KeychainStore {
    async fn read(&self, name: &str) -> Result<Secret, Error> {
        check(name)?;
        match self.layout {
            Layout::ItemPerSecret => self.read_item(name).await,
            Layout::Bundle => self
                .load_bundle()
                .await?
                .into_iter()
                .find(|(n, _)| n == name)
                .map(|(_, value)| value)
                .ok_or_else(|| Error::NotFound(name.to_string())),
        }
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
fn keychain_error(account: &str, e: KeychainError) -> Error {
    Error::Store(format!("Keychain, {account}: {e}"))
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
