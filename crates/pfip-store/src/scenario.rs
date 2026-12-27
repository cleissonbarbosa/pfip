//! Isolated database copies of the "what if" scenarios
//! (`docs/roadmap/especificacoes/fase-6-risco-e-projecoes.md`, section 2.10).
//!
//! FERROUSDB(FDB-19, https://github.com/cleissonbarbosa/ferrousDB/issues/12): a FerrousDB
//! branch cannot be opened as its own connection while `main` stays in use: `branch_switch`
//! moves every connection of the database. Each scenario is therefore a `save_copy` of the
//! database under `data/scenarios/`, opened as its own [`FerrousStore`] with the same key.
//! When FerrousDB opens a branch next to `main`, this module can move to branches.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use pfip_app::{AppError, BoxedResult, ReadFn, ScenarioPort, Store};

use crate::FerrousStore;

/// File extension of a scenario copy.
const COPY_EXTENSION: &str = ".ferrous";

/// [`ScenarioPort`] over `save_copy` files of the main database.
pub struct FerrousScenarioPort {
    main: Arc<FerrousStore>,
    dir: PathBuf,
    key: Option<[u8; 32]>,
    open: Mutex<HashMap<String, Arc<FerrousStore>>>,
}

impl std::fmt::Debug for FerrousScenarioPort {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FerrousScenarioPort")
            .field("dir", &self.dir)
            .field("encrypted", &self.key.is_some())
            .finish()
    }
}

impl FerrousScenarioPort {
    /// Copies of `main` go to `dir` (`data/scenarios/`), encrypted with `main`'s key.
    pub fn new(main: Arc<FerrousStore>, dir: impl Into<PathBuf>) -> Self {
        let key = main.runtime_key();
        Self {
            main,
            dir: dir.into(),
            key,
            open: Mutex::new(HashMap::new()),
        }
    }

    /// The directory of the copies.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn path_of(&self, storage: &str) -> Result<PathBuf, AppError> {
        validate_storage(storage)?;
        Ok(self.dir.join(storage))
    }

    fn opened(&self, storage: &str) -> Result<Arc<FerrousStore>, AppError> {
        let path = self.path_of(storage)?;
        let mut open = self.open.lock().map_err(|_| lock_error())?;
        if let Some(store) = open.get(storage) {
            return Ok(Arc::clone(store));
        }
        if !path.is_file() {
            return Err(AppError::not_found(
                "A cópia deste cenário não existe mais.",
                Vec::<String>::new(),
            ));
        }
        let store = match self.key {
            Some(key) => FerrousStore::open_encrypted(&path, key)?,
            None => FerrousStore::open_plain(&path)?,
        };
        // A copy made before an upgrade catches up with the schema of this binary.
        store.migrate()?;
        let store = Arc::new(store);
        open.insert(storage.to_string(), Arc::clone(&store));
        Ok(store)
    }
}

/// A copy's file name: letters, digits, `-` and `_`, ending in `.ferrous`. Never a path.
fn validate_storage(storage: &str) -> Result<(), AppError> {
    let stem = storage.strip_suffix(COPY_EXTENSION).unwrap_or("");
    let valid = !stem.is_empty()
        && stem.len() <= 80
        && stem
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if valid {
        Ok(())
    } else {
        Err(AppError::internal(
            "scenario-storage",
            "Nome de arquivo de cenário inválido.",
        ))
    }
}

fn lock_error() -> AppError {
    AppError::internal(
        "scenario-lock",
        "Falha ao acessar a lista de cenários abertos.",
    )
}

impl ScenarioPort for FerrousScenarioPort {
    fn create_copy(&self, storage: &str) -> Result<(), AppError> {
        let path = self.path_of(storage)?;
        fs::create_dir_all(&self.dir).map_err(|err| {
            tracing::error!(error = %err, "failed to create scenarios directory");
            AppError::internal("scenario-mkdir", "Falha ao criar o diretório de cenários.")
        })?;
        if path.exists() {
            return Err(AppError::internal(
                "scenario-exists",
                "Já existe uma cópia com este nome.",
            ));
        }
        self.main.database().save_copy(&path).map_err(|err| {
            tracing::error!(error = %err, "Database::save_copy failed for a scenario");
            AppError::internal(
                "scenario-copy",
                "Falha ao gerar a cópia do banco para o cenário.",
            )
        })
    }

    fn open(&self, storage: &str) -> Result<Arc<dyn Store>, AppError> {
        Ok(self.opened(storage)? as Arc<dyn Store>)
    }

    fn read_sync(&self, storage: &str, f: ReadFn) -> BoxedResult {
        self.opened(storage)?.read_direct(f)
    }

    fn close(&self, storage: &str) {
        if let Ok(mut open) = self.open.lock() {
            open.remove(storage);
        }
    }

    fn exists(&self, storage: &str) -> bool {
        self.path_of(storage).is_ok_and(|p| p.is_file())
    }

    fn delete(&self, storage: &str) -> Result<(), AppError> {
        self.close(storage);
        let path = self.path_of(storage)?;
        match fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(err) => {
                tracing::error!(error = %err, "failed to remove a scenario copy");
                Err(AppError::internal(
                    "scenario-delete",
                    "Falha ao apagar a cópia do cenário.",
                ))
            }
        }
    }

    fn list(&self) -> Result<Vec<String>, AppError> {
        let entries = match fs::read_dir(&self.dir) {
            Ok(entries) => entries,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(err) => {
                tracing::error!(error = %err, "failed to list the scenarios directory");
                return Err(AppError::internal(
                    "scenario-list",
                    "Falha ao listar as cópias de cenários.",
                ));
            }
        };
        let mut names: Vec<String> = entries
            .filter_map(Result::ok)
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|name| validate_storage(name).is_ok())
            .collect();
        names.sort();
        Ok(names)
    }
}

#[cfg(test)]
mod tests {
    use super::validate_storage;

    #[test]
    fn storage_is_a_plain_file_name() {
        assert!(validate_storage("scenario-20261208T201500Z-1.ferrous").is_ok());
        assert!(validate_storage("../pfip.ferrous").is_err());
        assert!(validate_storage("a/b.ferrous").is_err());
        assert!(validate_storage(".ferrous").is_err());
        assert!(validate_storage("scenario.db").is_err());
    }
}
