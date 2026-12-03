SELECT owner_name, count(*) AS pastes, sum(views) AS views
FROM pastes
WHERE status = 'active'
  AND visibility = 'public'
  AND created_at > now() - interval '30 days'
GROUP BY owner_name
ORDER BY pastes DESC, views DESC
LIMIT 10;
