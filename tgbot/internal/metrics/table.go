package metrics

var (
	routes = []string{"links_tokens", "links_get", "links_unlink", "links_visibility", "links_widget", "stars_invoice_links",
		"stars_refunds", "notify", "channel_announcements", "channel_announcement", "status", "users_erase", "audit", "audit_verify", "webhook", "not_found"}
	statuses = []string{"200", "201", "202", "204", "400", "401", "403", "404", "405", "409", "413", "415", "422", "429", "500", "503",
		"504"}
	hmacReasons = []string{"headers", "path", "query", "unknown_key", "skew", "signature", "actor", "replay"}
	updateKinds = []string{"command", "callback", "pre_checkout", "payment", "refunded", "membership", "ignored"}
	updateRes   = []string{"received", "duplicate", "done", "retry", "dead"}
	lanes       = []string{"payment", "interactive", "background"}
	methods     = []string{"getMe", "getUpdates", "setWebhook", "deleteWebhook", "getWebhookInfo", "setMyCommands", "getChat",
		"getChatMember", "sendMessage", "editMessageText", "editMessageReplyMarkup", "deleteMessage", "forwardMessage",
		"answerCallbackQuery", "sendInvoice", "createInvoiceLink", "answerPreCheckoutQuery", "refundStarPayment",
		"getStarTransactions", "leaveChat"}
	apiKinds = []string{"ok", "rate_limited", "not_modified", "not_found", "cannot_delete", "forbidden_chat", "blocked", "forbidden",
		"bad_request", "unauthorized", "server", "ambiguous", "conflict", "malformed"}
	scopes     = []string{"channel", "private", "probe", "global"}
	limitScope = []string{"channel", "private", "probe", "global", "user"}
	decisions  = []string{"none", "drop", "skip", "wait", "hold", "send", "announce", "retract", "keep", "edit"}
	reasons    = []string{"none", "gone", "protected", "suppressed", "stale", "moderated", "not_public", "expiring", "author", "flagged",
		"reported", "holding", "scan", "capped", "expired", "scan_pending"}
	annStates    = []string{"tracking", "queued", "live", "retracting", "retracted", "skipped", "dropped"}
	postKinds    = []string{"single", "digest"}
	postResults  = []string{"sent", "ambiguous", "failed", "edited", "deleted", "removed", "vanished"}
	ambiguous    = []string{"detected", "resolved_duplicate", "resolved_clean", "orphaned"}
	opScopes     = []string{"channel", "private", "probe"}
	linkEvents   = []string{"token", "claim", "create", "cancel", "remove", "hide", "show", "username", "widget", "invalid"}
	starsEvents  = []string{"invoice_link", "invoice", "precheck", "payment", "refund", "external_refund", "reconcile", "orphan"}
	starsResults = []string{"ok", "rejected", "failed", "duplicate", "auto_refund", "credited", "refunded", "detected", "payment"}
	seconds      = []float64{0.05, 0.1, 0.25, 0.5, 1, 2, 3, 5, 8, 15, 40}
	keydSeconds  = []float64{0.0001, 0.0003, 0.001, 0.003, 0.01, 0.03, 0.1, 0.3, 1, 2}
	keydErrors   = []string{"sealed", "denied", "malformed", "unknown_generation", "retired_generation", "auth_failed", "limit", "busy",
		"protocol", "unreachable"}
	service    = []string{"tgbot"}
	dmResults  = []string{"sent", "unlinked", "blocked", "skipped", "failed"}
	linkReport = []string{"ok", "retry", "gone"}
	throttled  = []string{"message", "group", "friend"}
	noticeKind = []string{"inbox", "message", "group", "friend"}
	dropReason = []string{"named", "off"}
	txModes    = []string{"read", "write"}
	txOutcomes = []string{"ok", "retried", "conflict", "timeout", "cancelled", "error"}
	keydStages = []string{"dial", "deadline", "write", "read"}
	keydKinds  = []string{"refused", "missing", "permission", "timeout", "canceled", "closed", "backoff"}
)

func label(name string, values []string) Label {
	return Label{Name: name, Values: values}
}

var Table = []Spec{
	{Name: "doxland_tg_http_requests_total", Help: "Internal API and webhook requests by route and status.", Kind: "counter",
		Labels: []Label{label("route", routes), label("status", statuses)}},
	{Name: "doxland_tg_hmac_failures_total", Help: "Refused internal API signatures by reason.", Kind: "counter",
		Labels: []Label{label("reason", hmacReasons)}},
	{Name: "doxland_tg_webhook_auth_failures_total", Help: "Webhook requests with a missing or wrong secret token.", Kind: "counter"},
	{Name: "doxland_tg_updates_total", Help: "Telegram updates by kind and result.", Kind: "counter",
		Labels: []Label{label("kind", updateKinds), label("result", updateRes)}},
	{Name: "doxland_tg_updates_pending", Help: "Queued updates per lane.", Kind: "gauge", Labels: []Label{label("lane", lanes)}},
	{Name: "doxland_tg_last_poll_ok_timestamp_seconds", Help: "Unix time of the last successful getUpdates call.", Kind: "gauge"},
	{Name: "doxland_tg_api_calls_total", Help: "Bot API calls by method and outcome kind.", Kind: "counter",
		Labels: []Label{label("method", methods), label("kind", apiKinds)}},
	{Name: "doxland_tg_api_seconds", Help: "Bot API call duration by method.", Kind: "histogram", Labels: []Label{label("method", methods)},
		Buckets: seconds},
	{Name: "doxland_tg_paused", Help: "1 while a sender scope is paused by a rate limit.", Kind: "gauge", Labels: []Label{label("scope", scopes)}},
	{Name: "doxland_tg_rate_limited_total", Help: "Rate limit hits by scope.", Kind: "counter", Labels: []Label{label("scope", limitScope)}},
	{Name: "doxland_tg_announcements_total", Help: "Announcement decisions by decision and reason.", Kind: "counter",
		Labels: []Label{label("decision", decisions), label("reason", reasons)}},
	{Name: "doxland_tg_announcements", Help: "Announcements per state.", Kind: "gauge", Labels: []Label{label("state", annStates)}},
	{Name: "doxland_tg_posts_total", Help: "Channel posts by kind and result.", Kind: "counter",
		Labels: []Label{label("kind", postKinds), label("result", postResults)}},
	{Name: "doxland_tg_ambiguous_total", Help: "Ambiguous channel sends by resolution.", Kind: "counter",
		Labels: []Label{label("result", ambiguous)}},
	{Name: "doxland_tg_feed_lag_seconds", Help: "Age of the newest channel feed row read.", Kind: "gauge"},
	{Name: "doxland_tg_ops_pending", Help: "Queued and in-flight operations per scope.", Kind: "gauge", Labels: []Label{label("scope", opScopes)}},
	{Name: "doxland_tg_links_total", Help: "Telegram link events.", Kind: "counter", Labels: []Label{label("event", linkEvents)}},
	{Name: "doxland_tg_stars_total", Help: "Telegram Stars events by result.", Kind: "counter",
		Labels: []Label{label("event", starsEvents), label("result", starsResults)}},
	{Name: "doxland_tg_precheck_seconds", Help: "Time from receiving a pre-checkout query to answering it.", Kind: "histogram", Buckets: seconds},
	{Name: "doxland_tg_channel_rights_ok", Help: "1 while the bot holds post, edit and delete rights in the channel.", Kind: "gauge"},
	{Name: "doxland_tg_leader", Help: "1 while this process is the leader.", Kind: "gauge"},
	{Name: "doxland_keyd_state", Help: "Key service state seen by this process: 0 unreachable, 1 sealed, 2 unsealed.", Kind: "gauge",
		Labels: []Label{label("service", service)}},
	{Name: "doxland_keyd_request_seconds", Help: "Duration of key service HELLO round trips.", Kind: "histogram", Buckets: keydSeconds},
	{Name: "doxland_keyd_errors_total", Help: "Key service errors by status.", Kind: "counter", Labels: []Label{label("status", keydErrors)}},
	{Name: "doxland_keyd_transport_errors_total", Help: "Key service socket failures by stage and kind.", Kind: "counter",
		Labels: []Label{label("stage", keydStages), label("kind", keydKinds)}},
	{Name: "doxland_keyd_keyring_revision", Help: "Keyring revision reported by the key service.", Kind: "gauge"},
	{Name: "doxland_keys_rewrap_remaining", Help: "Wrapped keys of this service still under an older key generation.", Kind: "gauge",
		Labels: []Label{label("service", service)}},
	{Name: "doxland_tg_notify_dm_total", Help: "Notification digests by result.", Kind: "counter", Labels: []Label{label("result", dmResults)}},
	{Name: "doxland_tg_notify_items_total", Help: "Notification items read from core.", Kind: "counter"},
	{Name: "doxland_tg_notify_last_run_timestamp_seconds", Help: "Unix time of the last completed notification run.", Kind: "gauge"},
	{Name: "doxland_tg_notify_link_reports_total", Help: "Link state reports to core by result.", Kind: "counter",
		Labels: []Label{label("result", linkReport)}},
	{Name: "doxland_tg_notify_throttled_total", Help: "Notification notices held back by their per-account interval, by kind.", Kind: "counter",
		Labels: []Label{label("kind", throttled)}},
	{Name: "doxland_tg_notify_total", Help: "Notification digests queued, by the kinds of lines they carry.", Kind: "counter",
		Labels: []Label{label("kind", noticeKind)}},
	{Name: "doxland_tg_notify_dropped_total", Help: "Message, group and friend items left out of a notice, by kind and reason.", Kind: "counter",
		Labels: []Label{label("kind", throttled), label("reason", dropReason)}},
	{Name: "doxland_tg_db_tx_total", Help: "Database transactions by mode and outcome.", Kind: "counter",
		Labels: []Label{label("mode", txModes), label("outcome", txOutcomes)}},
	{Name: "doxland_tg_db_tx_seconds", Help: "Duration of database transactions including retries, by mode.", Kind: "histogram",
		Labels: []Label{label("mode", txModes)}, Buckets: seconds},
}
