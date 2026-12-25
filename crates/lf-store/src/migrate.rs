//! Переход разделов состояния от старых версий к текущей.

use crate::StoreError;
use lf_core::history::Section;
use std::collections::BTreeMap;

/// Переводит содержимое раздела на одну версию вперёд.
pub type Upgrade = fn(&[u8]) -> Result<Vec<u8>, String>;

/// Цепочки переходов. Элемент `i` переводит версию `i + 1` в `i + 2`, поэтому текущая версия
/// раздела равна длине цепочки плюс один.
#[derive(Debug, Clone, Default)]
pub struct Migrations {
    chains: BTreeMap<String, Vec<Upgrade>>,
}

impl Migrations {
    #[must_use]
    pub fn with(mut self, section: &str, upgrades: &[Upgrade]) -> Self {
        self.chains.insert(section.to_owned(), upgrades.to_vec());
        self
    }

    pub fn apply(&self, mut section: Section) -> Result<Section, StoreError> {
        let chain = self
            .chains
            .get(&section.name)
            .ok_or_else(|| StoreError::Corrupt(format!("неизвестный раздел «{}»", section.name)))?;
        let current = chain.len() as u32 + 1;
        if section.version == 0 {
            let name = &section.name;
            return Err(StoreError::Corrupt(format!("раздел «{name}» без версии")));
        }
        if section.version > current {
            return Err(StoreError::TooNew {
                what: format!("раздел «{}»", section.name),
                found: section.version,
                supported: current,
            });
        }
        for upgrade in &chain[section.version as usize - 1..] {
            section.bytes = upgrade(&section.bytes).map_err(|message| StoreError::Upgrade {
                section: section.name.clone(),
                from: section.version,
                message,
            })?;
            section.version += 1;
        }
        Ok(section)
    }
}
