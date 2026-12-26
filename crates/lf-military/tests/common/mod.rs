//! Общее для проверок командования.

use lf_military::command::CommandRules;

/// Штаб, который читает сводки без ошибки.
pub fn rules() -> CommandRules {
    CommandRules {
        error: 0.0,
        alarm: 1.0,
        gap: 0.05,
        floor: 0.8,
        tired: 0.5,
        rested: 0.15,
        hungry: 0.8,
        fed: 0.95,
        kept: 0.7,
        transfer_days: 5,
        patience_days: 60,
    }
}
