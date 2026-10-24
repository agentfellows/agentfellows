//! Where an application's secrets are kept, and the rule that only one
//! program reads them. Tools that need a key are given a grant through
//! agent-coffer; the program that redeems it, the broker, is the only one
//! holding a store that reads. Every other program holds `Sealed`, which
//! refuses every read, so a flaw in it cannot leak a key.
//!
//! The stores: the macOS login Keychain, Google Cloud Secret Manager, or a
//! file for tests and a first try. The application chooses one from its
//! own settings.

use std::path::PathBuf;

#[cfg(target_os = "macos")]
use agent_coffer::KeychainStore;
use agent_coffer::{Credentials, FileStore, GoogleStore, Secret, Store};

/// Where the secrets are kept.
pub enum SecretStore {
    /// `name = value` lines in a file only its owner can read.
    File(FileStore),
    /// Google Cloud Secret Manager, in one project. Boxed: it is much larger
    /// than a file's path, and an enum is as large as its largest variant.
    Google(Box<GoogleStore>),
    /// The macOS login Keychain, readable without asking only by the
    /// program that put the secrets there.
    #[cfg(target_os = "macos")]
    Keychain(KeychainStore),
}

impl SecretStore {
    pub fn file(path: impl Into<PathBuf>) -> SecretStore {
        SecretStore::File(FileStore::new(path))
    }

    /// Google Cloud Secret Manager in `project`, signed in as Google's own
    /// tools find it (never a key file).
    pub async fn google(project: &str) -> Result<SecretStore, String> {
        let credentials = Credentials::find().await.map_err(|e| e.to_string())?;
        Ok(SecretStore::Google(Box::new(GoogleStore::new(
            project.to_string(),
            credentials,
        ))))
    }

    /// Every secret in one Keychain item of `service`, so macOS asks about
    /// one item after the program is rebuilt, not one per secret.
    #[cfg(target_os = "macos")]
    pub fn keychain(service: &str) -> SecretStore {
        SecretStore::Keychain(KeychainStore::bundled(service))
    }

    /// The names of the secrets it holds, never their values: a check that
    /// it is safe and reachable. A file that does not exist holds none.
    pub async fn names(&self) -> Result<Vec<String>, agent_coffer::Error> {
        match self {
            SecretStore::File(f) if !f.path().exists() => Ok(Vec::new()),
            SecretStore::File(f) => f.names().await,
            SecretStore::Google(g) => g.names().await,
            #[cfg(target_os = "macos")]
            SecretStore::Keychain(k) => k.names().await,
        }
    }

    /// Puts a secret in the store, replacing its value: a person giving the
    /// application a key. The file and the Keychain take one; Google's is
    /// changed with its own tools.
    pub async fn put(&self, name: &str, value: &Secret) -> Result<(), agent_coffer::Error> {
        match self {
            SecretStore::File(f) => f.put(name, value).await,
            #[cfg(target_os = "macos")]
            SecretStore::Keychain(k) => k.put(name, value).await,
            SecretStore::Google(_) => Err(read_only(self)),
        }
    }

    /// Removes a secret from the store, where `put` works.
    pub async fn remove(&self, name: &str) -> Result<(), agent_coffer::Error> {
        match self {
            SecretStore::File(f) => f.remove(name).await,
            #[cfg(target_os = "macos")]
            SecretStore::Keychain(k) => k.remove(name).await,
            SecretStore::Google(_) => Err(read_only(self)),
        }
    }

    /// Whether `put` and `remove` work on this store.
    pub fn writable(&self) -> bool {
        !matches!(self, SecretStore::Google(_))
    }

    /// What it is, for a person to read: the file's path or the project.
    pub fn describe(&self) -> String {
        match self {
            SecretStore::File(f) => format!("secrets file {}", f.path().display()),
            SecretStore::Google(g) => format!("Google Secret Manager, project {}", g.project()),
            #[cfg(target_os = "macos")]
            SecretStore::Keychain(k) => format!("Keychain, service {}", k.service()),
        }
    }
}

/// Copies every secret in the file into the Keychain, as this program, so
/// it may read them without asking. Answers the names copied, never a
/// value. The file is left in place for its owner to delete.
#[cfg(target_os = "macos")]
pub async fn file_to_keychain(
    file: &FileStore,
    keychain: &KeychainStore,
) -> Result<Vec<String>, agent_coffer::Error> {
    let names = file.names().await?;
    for name in &names {
        let value = file.read(name).await?;
        keychain.put(name, &value).await?;
    }
    Ok(names)
}

fn read_only(store: &SecretStore) -> agent_coffer::Error {
    agent_coffer::Error::Invalid(format!(
        "{} is changed with its own tools; the file and the Keychain take a key here",
        store.describe()
    ))
}

// Each read goes to the store the application chose.
impl Store for SecretStore {
    async fn read(&self, name: &str) -> Result<Secret, agent_coffer::Error> {
        match self {
            // No file yet is no secrets yet, as for `names`.
            SecretStore::File(f) if !f.path().exists() => {
                Err(agent_coffer::Error::NotFound(name.to_string()))
            }
            SecretStore::File(f) => f.read(name).await,
            SecretStore::Google(g) => g.read(name).await,
            #[cfg(target_os = "macos")]
            SecretStore::Keychain(k) => k.read(name).await,
        }
    }
}

/// The store every program but the broker gives agent-coffer: grants are
/// made and revoked in the database, which needs no store, and nothing is
/// read. `reader` names the program that does read, for the refusal.
pub struct Sealed {
    pub reader: String,
}

impl Sealed {
    pub fn new(reader: &str) -> Sealed {
        Sealed {
            reader: reader.to_string(),
        }
    }
}

impl Store for Sealed {
    async fn read(&self, name: &str) -> Result<Secret, agent_coffer::Error> {
        Err(agent_coffer::Error::Invalid(format!(
            "{name}: secrets are read only by {}",
            self.reader
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn the_sealed_store_reads_nothing_and_names_the_reader() {
        let err = Sealed::new("the-broker").read("a_key").await.unwrap_err();
        assert_eq!(
            err.to_string(),
            agent_coffer::Error::Invalid("a_key: secrets are read only by the-broker".into())
                .to_string()
        );
    }

    #[tokio::test]
    async fn a_file_store_takes_a_key_and_removes_it() {
        let dir = std::env::temp_dir().join(format!("cp-secrets-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("secrets");
        let _ = std::fs::remove_file(&path);
        let store = SecretStore::file(&path);
        assert!(store.names().await.unwrap().is_empty(), "no file, no names");
        assert!(matches!(
            store.read("a_key").await,
            Err(agent_coffer::Error::NotFound(_))
        ));
        assert!(store.writable());
        store
            .put("a_key", &Secret::new("value".to_string()))
            .await
            .unwrap();
        assert_eq!(store.read("a_key").await.unwrap().expose(), "value");
        store.remove("a_key").await.unwrap();
        assert!(store.names().await.unwrap().is_empty());
        assert_eq!(store.describe(), format!("secrets file {}", path.display()));
    }
}
