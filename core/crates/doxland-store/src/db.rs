use std::future::Future;
use std::ops::{Deref, DerefMut};
use std::time::{Duration, Instant};

use sqlx::pool::PoolConnection;
use sqlx::{AssertSqlSafe, Executor, PgConnection, Postgres, SqlSafeStr, Transaction};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::Store;
use crate::error::{StoreError, StoreResult};
use crate::types::{InvalidValue, Keyset, PAGE_LIMIT_MAX, Page, PageRequest, PasteId};

pub(crate) const PIN_LOCK: i32 = 7102;
pub(crate) const API_KEY_LOCK: i32 = 7101;
pub(crate) const AUDIT_LOCK: i32 = 7103;
pub(crate) const BLOB_FILE_LOCK: i32 = 7104;
pub(crate) const IDEMPOTENCY_LOCK: i32 = 7105;
pub(crate) const COLLECTION_LOCK: i32 = 7106;
pub(crate) const BOOKMARK_LOCK: i32 = 7107;
pub(crate) const TRENDING_LOCK: i32 = 7108;
pub(crate) const STATS_LOCK: i32 = 7109;
pub(crate) const MIGRATE_LOCK: i32 = 7110;
pub(crate) const PROFILE_LOCK: i32 = 7111;
pub(crate) const FEED_LOCK: i32 = 7112;
pub(crate) const ACQUIRE_MAX: Duration = Duration::from_secs(5);
pub const READ_STATEMENT_TIMEOUT: Duration = Duration::from_secs(5);
pub const WRITE_STATEMENT_TIMEOUT: Duration = Duration::from_secs(30);
pub const STATEMENT_TIMEOUT_MIN: Duration = Duration::from_millis(50);
pub const SLOW_QUERY: Duration = Duration::from_millis(250);
pub(crate) const STALE_IDLE: Duration = Duration::from_secs(30);
const RESET_WAIT: Duration = Duration::from_secs(35);

pub(crate) fn stale(idle_for: Duration) -> bool {
    idle_for >= STALE_IDLE
}

pub(crate) type Tx = Transaction<'static, Postgres>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Read,
    Write,
}

pub(crate) fn statement_budget(
    mode: Mode,
    deadline: Option<Instant>,
    now: Instant,
) -> StoreResult<Duration> {
    match mode {
        Mode::Write => Ok(WRITE_STATEMENT_TIMEOUT),
        Mode::Read => {
            let Some(deadline) = deadline else {
                return Ok(READ_STATEMENT_TIMEOUT);
            };
            let left = deadline.saturating_duration_since(now);
            if left.is_zero() {
                return Err(deadline_reached());
            }
            Ok(left.clamp(STATEMENT_TIMEOUT_MIN, READ_STATEMENT_TIMEOUT))
        }
    }
}

pub(crate) fn millis(budget: Duration) -> u64 {
    u64::try_from(budget.as_millis()).unwrap_or(u64::MAX)
}

#[derive(Debug)]
pub(crate) struct Conn {
    inner: Option<PoolConnection<Postgres>>,
    reset: bool,
}

impl Deref for Conn {
    type Target = PgConnection;

    fn deref(&self) -> &PgConnection {
        self.inner
            .as_deref()
            .unwrap_or_else(|| unreachable!("a store connection is present until it is dropped"))
    }
}

impl DerefMut for Conn {
    fn deref_mut(&mut self) -> &mut PgConnection {
        self.inner
            .as_deref_mut()
            .unwrap_or_else(|| unreachable!("a store connection is present until it is dropped"))
    }
}

impl Drop for Conn {
    fn drop(&mut self) {
        let Some(mut conn) = self.inner.take() else {
            return;
        };
        if !self.reset {
            return;
        }
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            conn.close_on_drop();
            return;
        };
        runtime.spawn(async move {
            let reset =
                tokio::time::timeout(RESET_WAIT, (&mut *conn).execute("RESET statement_timeout"))
                    .await;
            if !matches!(reset, Ok(Ok(_))) {
                metrics::counter!("doxland_store_session_reset_failed_total").increment(1);
                conn.close_on_drop();
            }
        });
    }
}

pub(crate) fn db(error: sqlx::Error) -> StoreError {
    StoreError::database(crate::error::UNNAMED, error)
}

fn deadline_reached() -> StoreError {
    tracing::warn!(
        code = "store_deadline",
        "the request deadline ended the wait for a database connection"
    );
    StoreError::Deadline
}

pub(crate) fn acquire_wait(deadline: Option<Instant>, now: Instant) -> StoreResult<Duration> {
    let Some(deadline) = deadline else {
        return Ok(ACQUIRE_MAX);
    };
    let left = deadline.saturating_duration_since(now);
    if left.is_zero() {
        return Err(deadline_reached());
    }
    Ok(left.min(ACQUIRE_MAX))
}

impl Store {
    async fn pooled(&self) -> StoreResult<PoolConnection<Postgres>> {
        let started = Instant::now();
        let wait = acquire_wait(self.deadline, started)?;
        let acquired = tokio::time::timeout(wait, self.pool.acquire()).await;
        metrics::histogram!("doxland_store_acquire_seconds")
            .record(started.elapsed().as_secs_f64());
        match acquired {
            Ok(acquired) => acquired.map_err(|error| {
                metrics::counter!("doxland_store_acquire_failures_total", "kind" => "pool")
                    .increment(1);
                db(error)
            }),
            Err(_) if wait < ACQUIRE_MAX => {
                metrics::counter!("doxland_store_acquire_failures_total", "kind" => "deadline")
                    .increment(1);
                Err(deadline_reached())
            }
            Err(_) => {
                metrics::counter!("doxland_store_acquire_failures_total", "kind" => "timeout")
                    .increment(1);
                Err(db(sqlx::Error::PoolTimedOut))
            }
        }
    }

    pub(crate) async fn acquire(&self) -> StoreResult<Conn> {
        let budget = statement_budget(self.mode, self.deadline, Instant::now())?;
        let mut conn = self.pooled().await?;
        if budget == READ_STATEMENT_TIMEOUT {
            return Ok(Conn {
                inner: Some(conn),
                reset: false,
            });
        }
        let set = sqlx::query("SELECT set_config('statement_timeout', $1, false)")
            .bind(format!("{}ms", millis(budget)))
            .execute(&mut *conn)
            .await;
        if let Err(error) = set {
            conn.close_on_drop();
            return Err(db(error));
        }
        Ok(Conn {
            inner: Some(conn),
            reset: true,
        })
    }

    fn opening(&self, statement: &'static str) -> StoreResult<sqlx::SqlStr> {
        let budget = statement_budget(self.mode, self.deadline, Instant::now())?;
        Ok(if budget == READ_STATEMENT_TIMEOUT {
            statement.into_sql_str()
        } else {
            AssertSqlSafe(format!(
                "{statement}; SET LOCAL statement_timeout = '{}ms'",
                millis(budget)
            ))
            .into_sql_str()
        })
    }

    pub(crate) async fn begin(&self) -> StoreResult<Tx> {
        let opening = self.opening("BEGIN")?;
        let conn = self.pooled().await?;
        Transaction::begin(conn, Some(opening)).await.map_err(db)
    }

    pub(crate) async fn begin_with(&self, statement: &'static str) -> StoreResult<Tx> {
        let opening = self.opening(statement)?;
        let conn = self.pooled().await?;
        Transaction::begin(conn, Some(opening)).await.map_err(db)
    }

    pub(crate) async fn timed<T, F>(&self, query: &'static str, work: F) -> StoreResult<T>
    where
        F: Future<Output = StoreResult<T>>,
    {
        let started = Instant::now();
        let result = Box::pin(work).await.map_err(|error| error.named(query));
        let elapsed = started.elapsed();
        crate::phases::add(elapsed);
        metrics::histogram!("doxland_store_query_seconds", "query" => query)
            .record(elapsed.as_secs_f64());
        if let Err(error) = &result {
            metrics::counter!(
                "doxland_store_query_errors_total",
                "query" => query,
                "kind" => error.kind()
            )
            .increment(1);
        }
        if elapsed >= SLOW_QUERY {
            metrics::counter!("doxland_store_slow_queries_total", "query" => query).increment(1);
            tracing::warn!(
                code = "store_slow",
                query,
                duration_ms = millis(elapsed),
                "a store call was slow"
            );
        }
        result
    }
}

pub(crate) async fn xact_lock(
    conn: &mut sqlx::PgConnection,
    class: i32,
    key: i32,
) -> StoreResult<()> {
    sqlx::query("SELECT pg_advisory_xact_lock($1, $2)")
        .bind(class)
        .bind(key)
        .execute(&mut *conn)
        .await
        .map_err(db)?;
    Ok(())
}

pub(crate) async fn xact_lock_for(
    conn: &mut sqlx::PgConnection,
    class: i32,
    id: Uuid,
) -> StoreResult<()> {
    sqlx::query("SELECT pg_advisory_xact_lock($1, hashtext($2::uuid::text))")
        .bind(class)
        .bind(id)
        .execute(&mut *conn)
        .await
        .map_err(db)?;
    Ok(())
}

pub(crate) fn unique_violation(error: &sqlx::Error, constraints: &[&str]) -> bool {
    error.as_database_error().is_some_and(|e| {
        e.is_unique_violation() && e.constraint().is_some_and(|c| constraints.contains(&c))
    })
}

pub(crate) fn check_violation(error: &sqlx::Error, constraints: &[&str]) -> bool {
    error.as_database_error().is_some_and(|e| {
        e.is_check_violation() && e.constraint().is_some_and(|c| constraints.contains(&c))
    })
}

pub(crate) fn corrupt_row(what: &'static str) -> StoreError {
    db(sqlx::Error::Decode(Box::new(InvalidValue(what))))
}

pub(crate) fn limit(limit: u32) -> usize {
    usize::try_from(limit.clamp(1, PAGE_LIMIT_MAX)).unwrap_or(1)
}

pub(crate) fn fetch_limit(limit: usize) -> i64 {
    i64::try_from(limit.saturating_add(1)).unwrap_or(i64::from(PAGE_LIMIT_MAX) + 1)
}

pub(crate) fn after_paste(
    page: &PageRequest,
) -> StoreResult<(Option<OffsetDateTime>, Option<String>)> {
    match &page.after {
        None => Ok((None, None)),
        Some(keyset) => {
            let id = PasteId::parse(&keyset.id).map_err(|_| InvalidValue("cursor"))?;
            Ok((Some(keyset.at), Some(id.as_str().to_owned())))
        }
    }
}

pub(crate) fn after_collection(
    page: &PageRequest,
) -> StoreResult<(Option<OffsetDateTime>, Option<String>)> {
    match &page.after {
        None => Ok((None, None)),
        Some(keyset) => {
            let id = crate::types::CollectionId::parse(&keyset.id)
                .map_err(|_| InvalidValue("cursor"))?;
            Ok((Some(keyset.at), Some(id.as_str().to_owned())))
        }
    }
}

pub(crate) fn after_uuid(
    page: &PageRequest,
) -> StoreResult<(Option<OffsetDateTime>, Option<Uuid>)> {
    match &page.after {
        None => Ok((None, None)),
        Some(keyset) => Ok((Some(keyset.at), Some(strict_uuid(&keyset.id)?))),
    }
}

pub(crate) fn strict_uuid(value: &str) -> StoreResult<Uuid> {
    let parsed = Uuid::try_parse(value).map_err(|_| InvalidValue("cursor"))?;
    if parsed.hyphenated().to_string() == value {
        Ok(parsed)
    } else {
        Err(StoreError::Invalid(InvalidValue("cursor")))
    }
}

pub(crate) fn page<T>(mut items: Vec<T>, limit: usize, key: impl Fn(&T) -> Keyset) -> Page<T> {
    if items.len() > limit {
        items.truncate(limit);
        let next = items.last().map(key);
        Page { items, next }
    } else {
        Page { items, next: None }
    }
}

pub(crate) fn lock_key(hash: &[u8; 32]) -> i32 {
    i32::from_be_bytes([hash[0], hash[1], hash[2], hash[3]])
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
    use sqlx::{PgPool, Row};

    use super::*;
    use crate::error::DbKind;

    async fn single(pool: &PgPool) -> PgPool {
        let read = format!("{}ms", millis(READ_STATEMENT_TIMEOUT));
        let options: PgConnectOptions = (*pool.connect_options())
            .clone()
            .options([("statement_timeout", read.as_str())]);
        PgPoolOptions::new()
            .max_connections(1)
            .connect_with(options)
            .await
            .unwrap()
    }

    async fn store(pool: PgPool) -> Store {
        Store::from_pool(
            pool,
            Path::new("/nonexistent"),
            crate::Keys::new(crate::testkeyd::keyd().await),
        )
    }

    async fn shown(conn: &mut PgConnection) -> String {
        sqlx::query("SHOW statement_timeout")
            .fetch_one(conn)
            .await
            .unwrap()
            .get::<String, _>(0)
    }

    async fn settled(pool: &PgPool) -> String {
        for _ in 0..200 {
            if pool.num_idle() == 1 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        let mut conn = pool.acquire().await.unwrap();
        shown(&mut conn).await
    }

    #[test]
    fn only_connections_idle_past_the_threshold_are_pinged() {
        assert!(!stale(Duration::ZERO));
        assert!(!stale(Duration::from_millis(29_999)));
        assert!(stale(STALE_IDLE));
        assert!(stale(Duration::from_mins(9)));
    }

    #[test]
    fn page_limits_are_clamped_and_never_overflow() {
        assert_eq!(limit(0), 1);
        assert_eq!(limit(u32::MAX), usize::try_from(PAGE_LIMIT_MAX).unwrap());
        assert_eq!(fetch_limit(20), 21);
        assert_eq!(fetch_limit(usize::MAX), i64::from(PAGE_LIMIT_MAX) + 1);
        assert_eq!(lock_key(&[0x80; 32]), i32::from_be_bytes([0x80; 4]));
        assert!(strict_uuid("0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b").is_ok());
        for bad in [
            "0199A2B4-1C3D-7E5F-8A9B-0C1D2E3F4A5B",
            "0199a2b41c3d7e5f8a9b0c1d2e3f4a5b",
            "{0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b}",
            "",
        ] {
            assert!(strict_uuid(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn budgets_follow_the_mode_and_the_deadline() {
        let now = Instant::now();
        assert_eq!(
            statement_budget(Mode::Write, None, now).unwrap(),
            WRITE_STATEMENT_TIMEOUT
        );
        assert_eq!(
            statement_budget(Mode::Write, Some(now), now).unwrap(),
            WRITE_STATEMENT_TIMEOUT
        );
        assert_eq!(
            statement_budget(Mode::Read, None, now).unwrap(),
            READ_STATEMENT_TIMEOUT
        );
        assert_eq!(
            statement_budget(Mode::Read, Some(now + Duration::from_mins(1)), now).unwrap(),
            READ_STATEMENT_TIMEOUT
        );
        assert_eq!(
            statement_budget(Mode::Read, Some(now + Duration::from_millis(1200)), now).unwrap(),
            Duration::from_millis(1200)
        );
        assert_eq!(
            statement_budget(Mode::Read, Some(now + Duration::from_millis(3)), now).unwrap(),
            STATEMENT_TIMEOUT_MIN
        );
        assert!(matches!(
            statement_budget(Mode::Read, Some(now), now),
            Err(StoreError::Deadline)
        ));
        assert_eq!(millis(Duration::from_secs(5)), 5_000);
    }

    #[sqlx::test(migrations = false)]
    async fn reads_keep_the_short_default_and_writes_get_thirty_seconds(pool: PgPool) {
        let pool = single(&pool).await;
        let base = store(pool.clone()).await;
        let reads = base.scoped(None, None, Mode::Read);
        {
            let mut conn = reads.acquire().await.unwrap();
            assert_eq!(shown(&mut conn).await, "5s");
        }
        {
            let mut conn = base.acquire().await.unwrap();
            assert_eq!(shown(&mut conn).await, "30s");
        }
        assert_eq!(settled(&pool).await, "5s");
        let near = base.scoped(
            None,
            Some(Instant::now() + Duration::from_millis(1500)),
            Mode::Read,
        );
        {
            let mut conn = near.acquire().await.unwrap();
            let value = shown(&mut conn).await;
            assert!(value.ends_with("ms") || value == "1s", "{value}");
        }
        assert_eq!(settled(&pool).await, "5s");
    }

    #[sqlx::test(migrations = false)]
    async fn transactions_set_their_budget_locally(pool: PgPool) {
        let pool = single(&pool).await;
        let base = store(pool.clone()).await;
        let mut tx = base.begin().await.unwrap();
        assert_eq!(shown(&mut tx).await, "30s");
        tx.commit().await.unwrap();
        let mut tx = base
            .scoped(None, None, Mode::Read)
            .begin_with("BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY")
            .await
            .unwrap();
        assert_eq!(shown(&mut tx).await, "5s");
        let level: String = sqlx::query_scalar("SHOW transaction_isolation")
            .fetch_one(&mut *tx)
            .await
            .unwrap();
        assert_eq!(level, "repeatable read");
        tx.rollback().await.unwrap();
        let tx = base.begin().await.unwrap();
        tx.rollback().await.unwrap();
        assert_eq!(settled(&pool).await, "5s");
    }

    #[sqlx::test(migrations = false)]
    async fn a_read_past_its_budget_is_cancelled_by_the_server(pool: PgPool) {
        let pool = single(&pool).await;
        let base = store(pool.clone()).await;
        let near = base.scoped(
            None,
            Some(Instant::now() + Duration::from_millis(300)),
            Mode::Read,
        );
        let started = Instant::now();
        let slow = near
            .timed("test_sleep", async {
                let mut conn = near.acquire().await?;
                sqlx::query("SELECT pg_sleep(3)")
                    .execute(&mut *conn)
                    .await
                    .map_err(db)
            })
            .await;
        let error = slow.unwrap_err();
        assert_eq!(error.kind(), "statement_timeout");
        assert!(started.elapsed() < Duration::from_secs(2));
        assert_eq!(settled(&pool).await, "5s");
    }

    const CANARY: &str = "canary-7f3e1b9a-value";

    async fn failing(store: &Store, op: &'static str, sql: &'static str) -> StoreError {
        store
            .timed(op, async {
                let mut conn = store.acquire().await?;
                sqlx::query(sql)
                    .bind(CANARY)
                    .execute(&mut *conn)
                    .await
                    .map_err(db)?;
                Ok(())
            })
            .await
            .unwrap_err()
    }

    #[sqlx::test(migrations = false)]
    async fn database_errors_name_their_statement_kind_and_never_a_value(pool: PgPool) {
        let base = store(pool.clone()).await;
        sqlx::raw_sql(
            "CREATE SCHEMA named_errors; CREATE TABLE named_errors.parent (id text PRIMARY KEY); \
             CREATE TABLE named_errors.child (id text REFERENCES named_errors.parent (id), \
             note text CHECK (note IS NULL OR length(note) < 5)); \
             INSERT INTO named_errors.parent VALUES ('canary-7f3e1b9a-value')",
        )
        .execute(&pool)
        .await
        .unwrap();
        let cases = [
            (
                "named_unique",
                "INSERT INTO named_errors.parent VALUES ($1)",
                DbKind::Unique,
                "database_unique",
            ),
            (
                "named_foreign",
                "INSERT INTO named_errors.child (id) VALUES ($1 || 'x')",
                DbKind::ForeignKey,
                "database_foreign_key",
            ),
            (
                "named_check",
                "INSERT INTO named_errors.child (note) VALUES ($1)",
                DbKind::Check,
                "database_check",
            ),
            ("named_other", "SELECT $1::int", DbKind::Other, "database"),
        ];
        for (op, sql, kind, label) in cases {
            let error = failing(&base, op, sql).await;
            assert_eq!(error.op(), Some(op), "{op}");
            assert_eq!(error.db_kind(), Some(kind), "{op}");
            assert_eq!(error.kind(), label, "{op}");
            let shown = error.to_string();
            assert_eq!(shown, format!("database error in {op}: {}", kind.label()));
            assert!(!shown.contains(CANARY), "{op}");
        }
    }

    #[sqlx::test(migrations = false)]
    async fn lock_and_deadline_errors_are_classified(pool: PgPool) {
        let base = store(pool.clone()).await;
        sqlx::raw_sql(
            "CREATE SCHEMA named_errors; CREATE TABLE named_errors.locked (id int PRIMARY KEY); INSERT INTO named_errors.locked VALUES (1)",
        )
        .execute(&pool)
        .await
        .unwrap();
        let mut holder = pool.begin().await.unwrap();
        sqlx::query("SELECT id FROM named_errors.locked WHERE id = 1 FOR UPDATE")
            .execute(&mut *holder)
            .await
            .unwrap();
        let locked = base
            .timed("named_lock", async {
                let mut conn = base.acquire().await?;
                sqlx::query("SELECT id FROM named_errors.locked WHERE id = 1 FOR UPDATE NOWAIT")
                    .execute(&mut *conn)
                    .await
                    .map_err(db)?;
                Ok(())
            })
            .await
            .unwrap_err();
        assert_eq!(locked.db_kind(), Some(DbKind::Lock));
        assert_eq!(locked.kind(), "database_lock");
        holder.rollback().await.unwrap();
        let near = base.scoped(
            None,
            Some(Instant::now() + Duration::from_millis(200)),
            Mode::Read,
        );
        let late = near
            .timed("named_deadline", async {
                let mut conn = near.acquire().await?;
                sqlx::query("SELECT pg_sleep(2)")
                    .execute(&mut *conn)
                    .await
                    .map_err(db)?;
                Ok(())
            })
            .await
            .unwrap_err();
        assert_eq!(late.op(), Some("named_deadline"));
        assert_eq!(late.db_kind(), Some(DbKind::Deadline));
        assert_eq!(late.kind(), "statement_timeout");
    }

    #[tokio::test]
    async fn the_innermost_name_wins_and_other_errors_pass_unchanged() {
        let pool = sqlx::postgres::PgPoolOptions::new()
            .connect_lazy("postgres://nobody@127.0.0.1:1/none")
            .unwrap();
        let base = store(pool).await;
        let nested = base
            .timed(
                "outer",
                base.timed("inner", async {
                    Err::<(), _>(db(sqlx::Error::RowNotFound))
                }),
            )
            .await
            .unwrap_err();
        assert_eq!(nested.op(), Some("inner"));
        let unnamed = base
            .timed("outer", async {
                Err::<(), _>(db(sqlx::Error::PoolTimedOut))
            })
            .await
            .unwrap_err();
        assert_eq!(unnamed.op(), Some("outer"));
        assert_eq!(unnamed.db_kind(), Some(DbKind::Connection));
        assert_eq!(unnamed.kind(), "pool_timeout");
        let other = base
            .timed("outer", async { Err::<(), _>(StoreError::NotFound) })
            .await
            .unwrap_err();
        assert!(matches!(other, StoreError::NotFound));
        assert_eq!(other.op(), None);
        assert_eq!(corrupt_row("probe").db_kind(), Some(DbKind::Other));
        assert_eq!(corrupt_row("probe").op(), Some(crate::error::UNNAMED));
    }

    #[test]
    fn every_store_method_runs_inside_a_named_statement_family() {
        const OUTSIDE: [&str; 9] = [
            "acquire",
            "begin",
            "begin_with",
            "timed",
            "connect",
            "migrate",
            "ping",
            "reachable",
            "job_listener",
        ];
        const HANDLES: [&str; 7] = [
            "live", "media", "dm", "crews", "styles", "friends", "groups",
        ];
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut pending = vec![root];
        let mut unnamed = Vec::new();
        let mut methods = 0usize;
        while let Some(dir) = pending.pop() {
            for entry in std::fs::read_dir(&dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    pending.push(path);
                    continue;
                }
                let text = std::fs::read_to_string(&path).unwrap();
                let text = text
                    .split("#[cfg(test)]\nmod tests")
                    .next()
                    .unwrap_or_default();
                for block in text.split("\nimpl Store {").skip(1) {
                    let body = block.split("\n}\n").next().unwrap_or_default();
                    for method in body.split("\n    pub").skip(1) {
                        let Some(head) = method.split_once('(').map(|(head, _)| head) else {
                            continue;
                        };
                        let Some(name) = head
                            .strip_prefix(" async fn ")
                            .or_else(|| head.strip_prefix("(crate) async fn "))
                        else {
                            continue;
                        };
                        let name = name.split('<').next().unwrap_or(name).trim();
                        methods += 1;
                        let end = method.find("\n    }").unwrap_or(method.len());
                        let body = &method[..end];
                        let delegates = HANDLES
                            .iter()
                            .any(|handle| body.contains(&format!("self.{handle}().")));
                        if !body.contains("timed(") && !delegates && !OUTSIDE.contains(&name) {
                            unnamed.push(format!("{}: {name}", path.display()));
                        }
                    }
                }
            }
        }
        assert!(methods > 150, "{methods}");
        assert!(unnamed.is_empty(), "{unnamed:#?}");
    }
}
