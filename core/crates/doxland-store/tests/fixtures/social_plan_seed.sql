INSERT INTO user_directory (user_id, username, state, joined_at, version)
SELECT ('00000000-0000-7000-8000-' || lpad(to_hex(g.n), 12, '0'))::uuid, 'user_' || g.n,
       CASE WHEN g.n % 97 = 0 THEN 'banned' ELSE 'active' END, now() - make_interval(days => g.n % 400), 1
FROM generate_series(1, 2000) AS g(n);

INSERT INTO discovery (paste_id, owner_id, created_at, kind, since)
SELECT p.id, p.owner_id, p.created_at, p.kind, p.created_at
FROM pastes p
WHERE p.status = 'active' AND p.visibility = 'public' AND p.purpose IS NULL AND NOT p.encrypted
  AND NOT p.burn_after_read AND p.max_views IS NULL;

INSERT INTO follows (follower_id, followed_id, created_at)
SELECT a.user_id, b.user_id, now() - make_interval(mins => ((a.n * 31 + b.n) % 50000)::int)
FROM (SELECT user_id, row_number() OVER (ORDER BY user_id) AS n FROM user_directory) AS a
JOIN (SELECT user_id, row_number() OVER (ORDER BY user_id) AS n FROM user_directory) AS b
  ON b.n BETWEEN a.n + 1 AND a.n + 25;

INSERT INTO follow_notices (follower_id, followed_id, notified_at)
SELECT follower_id, followed_id, created_at FROM follows WHERE created_at > now() - interval '20 days';

INSERT INTO paste_reactions (paste_id, reaction, reactor_tag, author_tag, weight, tag_v, created_at)
SELECT d.paste_id, (ARRAY['plus', 'lol', 'heart', 'wow', 'hmm', 'thanks'])[1 + (g.n % 6)],
       sha256(convert_to(d.paste_id || ':' || g.n, 'UTF8')),
       CASE WHEN d.owner_id IS NULL THEN NULL ELSE sha256(convert_to(d.owner_id::text || ':' || (g.n % 300), 'UTF8')) END,
       round((1.0 / (1 + g.n % 4))::numeric, 4), 1, d.created_at + make_interval(mins => g.n)
FROM (SELECT paste_id, owner_id, created_at, row_number() OVER (ORDER BY paste_id) AS r FROM discovery) AS d
CROSS JOIN generate_series(1, 3) AS g(n)
WHERE d.r % 2 = 0;

INSERT INTO comment_reactions (comment_id, paste_id, reaction, reactor_tag, author_tag, weight, tag_v)
SELECT c.id, c.paste_id, (ARRAY['plus', 'thanks', 'lol'])[1 + (g.n % 3)],
       sha256(convert_to(c.id::text || ':' || g.n, 'UTF8')),
       sha256(convert_to(c.author_id::text || ':' || (g.n % 50), 'UTF8')), 1, 1
FROM (SELECT id, paste_id, author_id FROM comments ORDER BY id LIMIT 20000) AS c
CROSS JOIN generate_series(1, 2) AS g(n);

INSERT INTO blocks (pair_tag, blocker_id, blocked_sealed, tag_v, created_at)
SELECT sha256(convert_to('block:' || g.n, 'UTF8')),
       ('00000000-0000-7000-8000-' || lpad(to_hex(1 + g.n % 2000), 12, '0'))::uuid,
       '\x44585331'::bytea || substr(sha256(convert_to('x' || g.n, 'UTF8')) || sha256(convert_to('y' || g.n, 'UTF8')) || sha256(convert_to('z' || g.n, 'UTF8')), 1, 63),
       1, now() - make_interval(mins => g.n)
FROM generate_series(1, 20000) AS g(n);

INSERT INTO notifications (user_id, type, actor_id, paste_id, created_at, updated_at, read_at)
SELECT ('00000000-0000-7000-8000-' || lpad(to_hex(1 + g.n % 2000), 12, '0'))::uuid,
       (ARRAY['comment', 'reply', 'mention', 'follow', 'following_paste'])[1 + (g.n % 5)],
       ('00000000-0000-7000-8000-' || lpad(to_hex(1 + (g.n * 7) % 2000), 12, '0'))::uuid,
       CASE WHEN g.n % 5 = 3 THEN NULL ELSE 'P' || lpad((1 + g.n % 200000)::text, 11, '0') END,
       now() - make_interval(mins => g.n % 100000), now() - make_interval(mins => g.n % 100000),
       CASE WHEN g.n % 3 = 0 THEN NULL ELSE now() - make_interval(mins => g.n % 1000) END
FROM generate_series(1, 200000) AS g(n);

INSERT INTO notify_deliveries (notification_id, user_id, created_at)
SELECT id, user_id, created_at FROM notifications WHERE read_at IS NULL LIMIT 30000;

INSERT INTO paste_similarity (paste_id, sim_v, sig, bands)
SELECT d.paste_id, 1,
       decode(repeat(lpad(to_hex(d.r % 4096), 8, '0'), 64), 'hex'),
       ARRAY(SELECT ((d.r * 31 + b) % 50000)::int8 FROM generate_series(1, 16) AS b)
FROM (SELECT paste_id, row_number() OVER (ORDER BY paste_id) AS r FROM discovery) AS d
WHERE d.r % 3 = 0;

INSERT INTO paste_milestones (paste_id, threshold)
SELECT paste_id, 10 FROM discovery WHERE owner_id IS NOT NULL ORDER BY paste_id LIMIT 20000;

INSERT INTO user_stats (user_id, pastes, views, reactions, followers, following, per_month, top, dirty, computed_at)
SELECT user_id, 1, 1, 1, 1, 1, array_fill(0, ARRAY[12]), ARRAY[]::text[], (row_number() OVER () % 10 = 0),
       now() - make_interval(mins => (row_number() OVER ())::int)
FROM user_directory;

INSERT INTO user_badges (user_id, badge)
SELECT user_id, b FROM user_directory CROSS JOIN unnest(ARRAY['first_paste', 'ten_pastes']) AS b;

INSERT INTO contests (week, theme, state, finalized_at)
SELECT (date_trunc('week', now()) - make_interval(weeks => g.n))::date, 'rain', 'final',
       date_trunc('week', now()) - make_interval(weeks => g.n) + interval '8 days 12 hours'
FROM generate_series(1, 20) AS g(n);

INSERT INTO contest_entries (week, paste_id, user_id, state, votes, place, accepted_at)
SELECT c.week, d.paste_id, d.owner_id, 'accepted', 0, NULL, now()
FROM contests c
CROSS JOIN LATERAL (SELECT paste_id, owner_id FROM discovery WHERE owner_id IS NOT NULL
                    AND owner_id IN (SELECT user_id FROM user_directory)
                    ORDER BY paste_id OFFSET (extract(week FROM c.week)::int * 150) LIMIT 100) AS d
ON CONFLICT DO NOTHING;

INSERT INTO contest_votes (week, vote_tag, voter_sealed, tag_v, paste_id, state, ip_tag)
SELECT e.week, sha256(convert_to(e.paste_id || ':' || g.n, 'UTF8')),
       '\x44585331'::bytea || substr(sha256(convert_to('v' || g.n, 'UTF8')) || sha256(convert_to('w' || g.n, 'UTF8')) || sha256(convert_to('u' || g.n, 'UTF8')), 1, 63),
       1, e.paste_id, CASE WHEN g.n % 10 = 0 THEN 'held' ELSE 'counted' END,
       substr(sha256(convert_to('ip' || (g.n % 40), 'UTF8')), 1, 16)
FROM contest_entries e CROSS JOIN generate_series(1, 10) AS g(n);

INSERT INTO social_fanout (paste_id, owner_id, queued_at, done_at)
SELECT d.paste_id, d.owner_id, d.created_at,
       CASE WHEN d.r % 50 = 0 THEN NULL ELSE d.created_at + interval '1 minute' END
FROM (SELECT paste_id, owner_id, created_at, row_number() OVER (ORDER BY paste_id) AS r
      FROM discovery WHERE owner_id IS NOT NULL) AS d;

INSERT INTO profile_banners (user_id, paste_id)
SELECT DISTINCT ON (owner_id) owner_id, paste_id
FROM discovery WHERE owner_id IS NOT NULL ORDER BY owner_id, paste_id;
