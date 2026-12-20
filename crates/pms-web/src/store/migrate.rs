//! Schema migrations (T31), written in Rust and keyed by schema version
//! (docs/PLAN.md 1.4).
//!
//! [`STEPS`] holds one [`Step`] per schema version. When the database opens
//! at an older version, `upgradeneeded` runs every step after that version,
//! once each and in order ([`plan`]). Steps are data, so the plan is tested
//! natively; `store::idb` applies their ops to IndexedDB. To change the
//! schema, add the next step here and raise [`SCHEMA_VERSION`].

use std::collections::BTreeSet;

/// The schema version this app opens the database at.
pub const SCHEMA_VERSION: u32 = 1;

/// One change to the database's object stores.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    /// Creates an object store with out-of-line string keys.
    CreateStore(&'static str),
    DeleteStore(&'static str),
}

/// What upgrading to `version` does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Step {
    pub version: u32,
    pub ops: &'static [Op],
}

/// Version 1: one object store per kind of record.
const V1: Step = Step {
    version: 1,
    ops: &[
        Op::CreateStore("settings"),
        Op::CreateStore("keys"),
        Op::CreateStore("products"),
        Op::CreateStore("offers"),
        Op::CreateStore("typed_prices"),
        Op::CreateStore("purchases"),
        Op::CreateStore("scans"),
    ],
};

/// Every step, oldest first.
pub const STEPS: &[Step] = &[V1];

/// Why a migration can't run.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum MigrateError {
    #[error("the saved data is at version {from}, newer than this app's {to}")]
    Downgrade { from: u32, to: u32 },
    #[error("the app has no step for version {0}")]
    Missing(u32),
    #[error("the app's steps are out of order at version {0}")]
    OutOfOrder(u32),
    #[error("{0}")]
    Schema(String),
}

/// The newest version `steps` reach.
pub fn latest(steps: &[Step]) -> u32 {
    steps.last().map_or(0, |step| step.version)
}

/// The steps that take a database from version `from` to `to`, in order.
/// `steps` must number 1, 2, 3… with none missing.
///
/// # Errors
/// [`MigrateError`] when `to` is older than `from`, a step is missing, or
/// the steps are out of order.
pub fn plan(steps: &[Step], from: u32, to: u32) -> Result<Vec<&Step>, MigrateError> {
    for (index, step) in steps.iter().enumerate() {
        if u32::try_from(index + 1).ok() != Some(step.version) {
            return Err(MigrateError::OutOfOrder(step.version));
        }
    }
    if from > to {
        return Err(MigrateError::Downgrade { from, to });
    }
    if to > latest(steps) {
        return Err(MigrateError::Missing(latest(steps) + 1));
    }
    Ok(steps
        .iter()
        .filter(|step| step.version > from && step.version <= to)
        .collect())
}

/// Applies `ops` to `stores`, the names of a database's object stores: the
/// pure model of what `upgradeneeded` does.
///
/// # Errors
/// [`MigrateError::Schema`] when an op creates a store that exists or
/// deletes one that doesn't.
pub fn apply(stores: &mut BTreeSet<String>, ops: &[Op]) -> Result<(), MigrateError> {
    for op in ops {
        match *op {
            Op::CreateStore(name) => {
                if !stores.insert(name.to_owned()) {
                    return Err(MigrateError::Schema(format!("the store {name} exists")));
                }
            }
            Op::DeleteStore(name) => {
                if !stores.remove(name) {
                    return Err(MigrateError::Schema(format!("there is no store {name}")));
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Kind;

    /// A future version 2: a new store, and one dropped.
    const V2: Step = Step {
        version: 2,
        ops: &[Op::CreateStore("receipts"), Op::DeleteStore("scans")],
    };
    const FUTURE: &[Step] = &[V1, V2];

    /// A database as the tests see it: a version, its stores, and the
    /// steps that ran, in order.
    #[derive(Default)]
    struct Database {
        version: u32,
        stores: BTreeSet<String>,
        ran: Vec<u32>,
    }

    impl Database {
        /// Opens at `version`, as IndexedDB does: runs `upgradeneeded`'s
        /// steps only when the database is older.
        fn open(&mut self, steps: &[Step], version: u32) -> Result<(), MigrateError> {
            if version == self.version {
                return Ok(());
            }
            for step in plan(steps, self.version, version)? {
                apply(&mut self.stores, step.ops)?;
                self.ran.push(step.version);
            }
            self.version = version;
            Ok(())
        }
    }

    #[test]
    fn version_1_creates_a_store_per_kind() {
        assert_eq!(SCHEMA_VERSION, latest(STEPS));
        let mut db = Database::default();
        db.open(STEPS, SCHEMA_VERSION).unwrap();
        let want: BTreeSet<String> = Kind::ALL
            .iter()
            .map(|kind| kind.store_name().to_owned())
            .collect();
        assert_eq!(db.stores, want);
        assert_eq!(db.ran, [1]);
        // Opening again at the same version runs nothing.
        db.open(STEPS, SCHEMA_VERSION).unwrap();
        assert_eq!(db.ran, [1]);
    }

    #[test]
    fn a_future_step_runs_once_and_in_order() {
        assert_eq!(plan(FUTURE, 0, 2).unwrap(), [&V1, &V2]);
        assert_eq!(plan(FUTURE, 1, 2).unwrap(), [&V2]);
        assert!(plan(FUTURE, 2, 2).unwrap().is_empty());

        // A v1 database meets the v2 app: only step 2 runs, once.
        let mut db = Database::default();
        db.open(STEPS, 1).unwrap();
        db.open(FUTURE, 2).unwrap();
        db.open(FUTURE, 2).unwrap();
        assert_eq!(db.ran, [1, 2]);
        assert!(db.stores.contains("receipts"));
        assert!(!db.stores.contains("scans"));
        assert_eq!(db.stores.len(), 7);

        // A new device on the v2 app runs both, in order.
        let mut fresh = Database::default();
        fresh.open(FUTURE, 2).unwrap();
        assert_eq!(fresh.ran, [1, 2]);
        assert_eq!(fresh.stores, db.stores);
    }

    #[test]
    fn plans_that_cant_run_are_refused() {
        assert_eq!(
            plan(FUTURE, 2, 1),
            Err(MigrateError::Downgrade { from: 2, to: 1 })
        );
        assert_eq!(plan(STEPS, 1, 2), Err(MigrateError::Missing(2)));
        assert_eq!(plan(&[V2, V1], 0, 2), Err(MigrateError::OutOfOrder(2)));
        assert_eq!(plan(&[V1, V1], 0, 2), Err(MigrateError::OutOfOrder(1)));
        let mut stores = BTreeSet::new();
        assert!(apply(&mut stores, &[Op::DeleteStore("scans")]).is_err());
        apply(&mut stores, &[Op::CreateStore("scans")]).unwrap();
        assert!(apply(&mut stores, &[Op::CreateStore("scans")]).is_err());
    }
}
