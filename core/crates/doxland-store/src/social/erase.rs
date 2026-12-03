use doxland_seal::Domain;
use sqlx::PgConnection;

use crate::db;
use crate::error::StoreResult;
use crate::types::UserId;

pub(crate) const ACCOUNT: [&str; 4] = [
    "DELETE FROM follow_notices WHERE follower_id = $1 OR followed_id = $1",
    "DELETE FROM profile_banners WHERE user_id = $1",
    "DELETE FROM social_fanout WHERE owner_id = $1",
    "DELETE FROM user_directory WHERE user_id = $1",
];

pub(crate) async fn account(conn: &mut PgConnection, user: UserId) -> StoreResult<()> {
    crate::keys::shred(conn, Domain::SOCIAL, &[&user.0.hyphenated().to_string()]).await?;
    for sql in ACCOUNT {
        sqlx::query(sql)
            .bind(user.0)
            .execute(&mut *conn)
            .await
            .map_err(db::db)?;
    }
    Ok(())
}
