use std::time::{Duration, Instant};

use sqlx::migrate::{MigrateError, Migrator};
use sqlx::{Connection, PgConnection};

use crate::Store;
use crate::db::{self, MIGRATE_LOCK};
use crate::error::{StoreError, StoreResult};

const LOCK_POLL: Duration = Duration::from_millis(250);
const LOCK_WAIT_MAX: Duration = Duration::from_mins(15);

pub(crate) const INVALID_INDEXES: &str = "SELECT c.relname::text FROM pg_catalog.pg_index i \
     JOIN pg_catalog.pg_class c ON c.oid = i.indexrelid \
     JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace \
     WHERE n.nspname = 'core' AND NOT i.indisvalid ORDER BY c.relname";

fn refused(message: &'static str) -> StoreError {
    StoreError::Migrate(MigrateError::Execute(sqlx::Error::Protocol(
        message.to_owned(),
    )))
}

async fn lock(conn: &mut PgConnection) -> StoreResult<()> {
    let started = Instant::now();
    loop {
        let locked: bool = sqlx::query_scalar("SELECT pg_try_advisory_lock($1, 0)")
            .bind(MIGRATE_LOCK)
            .fetch_one(&mut *conn)
            .await
            .map_err(db::db)?;
        if locked {
            return Ok(());
        }
        if started.elapsed() >= LOCK_WAIT_MAX {
            tracing::error!(
                code = "migration_lock_timeout",
                "another core process held the migration lock for too long"
            );
            return Err(refused("migration lock wait timed out"));
        }
        tokio::time::sleep(LOCK_POLL).await;
    }
}

async fn refuse_invalid_indexes(conn: &mut PgConnection) -> StoreResult<()> {
    let invalid: Vec<String> = sqlx::query_scalar(INVALID_INDEXES)
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    if invalid.is_empty() {
        return Ok(());
    }
    for index in &invalid {
        tracing::error!(
            code = "invalid_index",
            index = %index,
            "an index in schema core is invalid; drop it concurrently and restart"
        );
    }
    Err(refused("invalid index in schema core"))
}

pub(crate) const APPLIED: &str =
    "SELECT version, checksum, success FROM _sqlx_migrations ORDER BY version";
pub(crate) const HAS_LEDGER: &str = "SELECT EXISTS (SELECT 1 FROM pg_catalog.pg_tables \
     WHERE schemaname = 'core' AND tablename = '_sqlx_migrations')";

async fn current(conn: &mut PgConnection, migrator: &Migrator) -> StoreResult<bool> {
    let ledger: bool = sqlx::query_scalar(HAS_LEDGER)
        .fetch_one(&mut *conn)
        .await
        .map_err(db::db)?;
    if !ledger {
        return Ok(false);
    }
    let applied: Vec<(i64, Vec<u8>, bool)> = sqlx::query_as(APPLIED)
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    let wanted: Vec<(i64, &[u8])> = migrator
        .iter()
        .filter(|migration| !migration.migration_type.is_down_migration())
        .map(|migration| (migration.version, migration.checksum.as_ref()))
        .collect();
    Ok(applied.len() == wanted.len()
        && applied
            .iter()
            .zip(&wanted)
            .all(|((version, checksum, success), (want, sum))| {
                *success && version == want && checksum.as_slice() == *sum
            }))
}

async fn apply(conn: &mut PgConnection, migrator: &Migrator) -> StoreResult<usize> {
    sqlx::query("SET statement_timeout = 0")
        .execute(&mut *conn)
        .await
        .map_err(db::db)?;
    sqlx::query("SET lock_timeout = '10s'")
        .execute(&mut *conn)
        .await
        .map_err(db::db)?;
    lock(conn).await?;
    if current(conn, migrator).await? {
        refuse_invalid_indexes(conn).await?;
        return Ok(migrator.iter().count());
    }
    let exists: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM pg_catalog.pg_namespace WHERE nspname = 'core')",
    )
    .fetch_one(&mut *conn)
    .await
    .map_err(db::db)?;
    if !exists {
        sqlx::query("CREATE SCHEMA IF NOT EXISTS core")
            .execute(&mut *conn)
            .await
            .map_err(db::db)?;
    }
    refuse_invalid_indexes(conn).await?;
    migrator
        .run_direct(None, conn, false)
        .await
        .map_err(StoreError::Migrate)?;
    refuse_invalid_indexes(conn).await?;
    Ok(migrator.iter().count())
}

pub(crate) async fn run(store: &Store, migrator: &Migrator) -> StoreResult<()> {
    let options = store.pool.connect_options();
    let mut conn = PgConnection::connect_with(&options).await.map_err(db::db)?;
    let applied = apply(&mut conn, migrator).await;
    let closed = conn.close().await.map_err(db::db);
    let migrations = applied?;
    closed?;
    tracing::info!(
        code = "schema_current",
        migrations,
        "core schema is current"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::borrow::Cow;

    use sqlx::migrate::{Migration, MigrationType};
    use sqlx::postgres::PgPoolOptions;
    use sqlx::{PgPool, SqlSafeStr};

    use super::*;

    fn migrator(sql: &'static str) -> Migrator {
        Migrator::with_migrations(vec![Migration::new(
            1,
            Cow::Borrowed("slow"),
            MigrationType::Simple,
            sql.into_sql_str(),
            false,
        )])
    }

    #[sqlx::test(migrations = false)]
    async fn migrations_run_without_the_pool_statement_timeout(pool: PgPool) {
        let options = (*pool.connect_options())
            .clone()
            .options([("statement_timeout", "1s")]);
        let strict = PgPoolOptions::new()
            .max_connections(1)
            .connect_with(options)
            .await
            .unwrap();
        let refused: Result<(), sqlx::Error> = sqlx::query("SELECT pg_sleep(1.5)")
            .execute(&strict)
            .await
            .map(|_| ());
        assert!(refused.is_err());
        let dir = tempfile::tempdir().unwrap();
        let store = Store::from_pool(
            strict,
            dir.path(),
            crate::Keys::new(crate::testkeyd::keyd().await),
        );
        run(&store, &migrator("SELECT pg_sleep(2)")).await.unwrap();
        let held: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM pg_locks WHERE locktype = 'advisory' \
             AND classid = 7110 AND objid = 0 AND granted)",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert!(!held);
    }

    #[sqlx::test(migrations = false)]
    async fn a_current_schema_starts_without_any_schema_privilege(pool: PgPool) {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::from_pool(
            pool.clone(),
            dir.path(),
            crate::Keys::new(crate::testkeyd::keyd().await),
        );
        let first = migrator("CREATE TABLE core.runtime_probe (id int)");
        run(&store, &first).await.unwrap();
        sqlx::query("REVOKE CREATE ON SCHEMA core FROM CURRENT_USER")
            .execute(&pool)
            .await
            .unwrap();
        run(&store, &first).await.unwrap();
        let changed = migrator("CREATE TABLE core.runtime_probe_two (id int)");
        assert!(run(&store, &changed).await.is_err());
        sqlx::query("GRANT CREATE ON SCHEMA core TO CURRENT_USER")
            .execute(&pool)
            .await
            .unwrap();
        assert!(run(&store, &changed).await.is_err());
        let probes: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM pg_catalog.pg_tables WHERE schemaname = 'core' \
             AND tablename LIKE 'runtime_probe%'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(probes, 1);
    }

    #[sqlx::test(migrations = false)]
    async fn a_held_lock_makes_migrate_wait_and_then_continue(pool: PgPool) {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::from_pool(
            pool.clone(),
            dir.path(),
            crate::Keys::new(crate::testkeyd::keyd().await),
        );
        let mut holder = pool.acquire().await.unwrap();
        sqlx::query("SELECT pg_advisory_lock(7110, 0)")
            .execute(&mut *holder)
            .await
            .unwrap();
        let waiting = tokio::spawn({
            let store = store.clone();
            async move { run(&store, &migrator("SELECT 1")).await }
        });
        tokio::time::sleep(Duration::from_millis(600)).await;
        assert!(!waiting.is_finished());
        sqlx::query("SELECT pg_advisory_unlock(7110, 0)")
            .execute(&mut *holder)
            .await
            .unwrap();
        waiting.await.unwrap().unwrap();
    }
}
