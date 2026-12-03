<?php

declare(strict_types=1);

namespace Tests\Support;

final class PayFixtures
{
    public const USER_ID = '0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b';

    public const REF = '7kq2m9xd4hpazr1c';

    public const TRON_ADDRESS = 'TXyzABCDEFGHJKLMNPQRSTUVWXYZabcdeQ';

    public const TXID = '9f3c00000000000000000000000000000000000000000000000000000000a1b2';

    public const UUID_A = '0199a2b4-0000-7000-8000-00000000000a';

    public const UUID_B = '0199a2b4-0000-7000-8000-00000000000b';

    /**
     * @param  array<string, mixed>  $overrides
     * @return array<string, mixed>
     */
    public static function catalog(array $overrides = [], bool $signedIn = true): array
    {
        return array_merge([
            'price_version' => 1,
            'products' => [
                ['code' => 'rich', 'rank_to' => 'rich', 'usd_cents' => 1000, 'stars' => 1000, 'offered' => $signedIn, 'reason' => $signedIn ? null : 'account_required'],
                ['code' => 'elite', 'rank_to' => 'elite', 'usd_cents' => 2500, 'stars' => 2500, 'offered' => $signedIn, 'reason' => $signedIn ? null : 'account_required'],
                ['code' => 'upgrade', 'rank_to' => 'elite', 'usd_cents' => 1500, 'stars' => 1500, 'offered' => false, 'reason' => $signedIn ? 'rank_not_eligible' : 'account_required'],
            ],
            'methods' => [
                'crypto' => ['enabled' => true, 'networks' => [
                    ['code' => 'tron', 'state' => 'ok', 'assets' => [
                        ['code' => 'TRX', 'decimals' => 6, 'enabled' => true, 'min_cents' => 100, 'confirm_minutes' => 2],
                        ['code' => 'USDT', 'decimals' => 6, 'enabled' => true, 'min_cents' => 100, 'confirm_minutes' => 2],
                    ]],
                    ['code' => 'bitcoin', 'state' => 'down', 'assets' => [
                        ['code' => 'BTC', 'decimals' => 8, 'enabled' => true, 'min_cents' => 500, 'confirm_minutes' => 30],
                    ]],
                ]],
                'stars' => ['enabled' => true],
                'credit' => ['enabled' => true],
            ],
            'account' => $signedIn ? ['rank' => null, 'credit_cents' => 300, 'open_orders' => 0, 'frozen' => false] : null,
        ], $overrides);
    }

    /**
     * @param  array<string, mixed>  $overrides
     * @return array<string, mixed>
     */
    public static function invoice(array $overrides = []): array
    {
        return array_merge([
            'seq' => 1,
            'network' => 'tron',
            'asset' => 'USDT',
            'decimals' => 6,
            'address' => self::TRON_ADDRESS,
            'amount' => '22000213',
            'amount_text' => '22.000213',
            'due_cents' => 2200,
            'ton_comment' => null,
            'sol_reference' => null,
            'payment_uri' => null,
            'state' => 'open',
            'created_at' => '2026-11-03T09:00:00Z',
            'expires_at' => '2026-11-03T09:30:00Z',
            'seconds_left' => 1781,
            'transfers' => [],
        ], $overrides);
    }

    /**
     * @param  array<string, mixed>  $overrides
     * @return array<string, mixed>
     */
    public static function transfer(array $overrides = []): array
    {
        return array_merge([
            'txid' => self::TXID,
            'amount' => '22000213',
            'amount_text' => '22.000213',
            'state' => 'seen',
            'confirmations' => 7,
            'needed' => 19,
            'first_seen_at' => '2026-11-03T09:05:00Z',
        ], $overrides);
    }

    /**
     * @param  array<string, mixed>  $overrides
     * @return array<string, mixed>
     */
    public static function order(array $overrides = []): array
    {
        return array_merge([
            'ref' => self::REF,
            'product' => 'elite',
            'rank_from' => 'none',
            'rank_to' => 'elite',
            'method' => 'crypto',
            'origin' => 'site',
            'currency' => 'USD',
            'price' => 2500,
            'credit_applied_cents' => 300,
            'funded' => 300,
            'due' => 2200,
            'state' => 'open',
            'created_at' => '2026-11-03T09:00:00Z',
            'expires_at' => '2026-11-03T09:30:00Z',
            'seconds_left' => 1781,
            'settled_at' => null,
            'invoices' => [self::invoice()],
            'stars' => null,
            'review' => null,
            'actions' => ['cancel' => true, 'remainder' => false, 'claim' => true, 'stars_link' => false],
        ], $overrides);
    }

    /**
     * @param  array<string, mixed>  $overrides
     * @return array<string, mixed>
     */
    public static function starsOrder(array $overrides = []): array
    {
        return self::order(array_merge([
            'method' => 'stars',
            'currency' => 'XTR',
            'price' => 2500,
            'credit_applied_cents' => 0,
            'funded' => 0,
            'due' => 2500,
            'expires_at' => '2026-11-03T10:00:00Z',
            'seconds_left' => 3552,
            'invoices' => [],
            'stars' => ['stars' => 2500, 'link' => 'https://t.me/$AbCdEfGhIjKl', 'link_state' => 'ready'],
            'actions' => ['cancel' => true, 'remainder' => false, 'claim' => false, 'stars_link' => false],
        ], $overrides));
    }

    /**
     * @param  array<string, mixed>  $overrides
     * @return array<string, mixed>
     */
    public static function account(array $overrides = []): array
    {
        return array_merge([
            'rank' => 'rich',
            'version' => 2,
            'grants' => [
                ['id' => self::UUID_A, 'rank' => 'rich', 'kind' => 'purchase', 'order_ref' => self::REF, 'granted_at' => '2026-11-03T09:10:00Z', 'revoked_at' => null, 'revoke_kind' => null],
            ],
            'credit_cents' => 300,
            'open_orders' => 0,
            'frozen' => false,
        ], $overrides);
    }

    /**
     * @param  array<string, mixed>  $overrides
     * @return array<string, mixed>
     */
    public static function orderSummary(array $overrides = []): array
    {
        return array_merge([
            'ref' => self::REF,
            'product' => 'rich',
            'method' => 'crypto',
            'state' => 'fulfilled',
            'price' => 1000,
            'currency' => 'USD',
            'created_at' => '2026-11-03T09:00:00Z',
            'settled_at' => '2026-11-03T09:10:00Z',
        ], $overrides);
    }

    /**
     * @param  array<string, mixed>  $overrides
     * @return array<string, mixed>
     */
    public static function creditEntry(array $overrides = []): array
    {
        return array_merge(['at' => '2026-11-03T09:10:00Z', 'kind' => 'order.fulfil', 'amount_cents' => 300, 'order_ref' => self::REF], $overrides);
    }

    /**
     * @param  array<string, mixed>  $overrides
     * @return array<string, mixed>
     */
    public static function adminTransfer(array $overrides = []): array
    {
        return array_merge([
            'id' => self::UUID_B,
            'network' => 'tron',
            'asset' => 'USDT',
            'txid' => self::TXID,
            'position' => 'ev:0',
            'to_address' => self::TRON_ADDRESS,
            'memo' => null,
            'reference' => null,
            'amount' => '21400213',
            'amount_text' => '21.400213',
            'state' => 'final',
            'match' => 'matched',
            'confirmations' => 19,
            'needed' => 19,
            'block_height' => 66012345,
            'block_hash' => str_repeat('ab', 32),
            'block_time' => '2026-11-03T09:05:00Z',
            'first_seen_at' => '2026-11-03T09:04:00Z',
            'finalized_at' => '2026-11-03T09:06:00Z',
            'value_cents' => 2140,
            'order_ref' => self::REF,
        ], $overrides);
    }

    /**
     * @param  array<string, mixed>  $overrides
     * @return array<string, mixed>
     */
    public static function reviewItem(array $overrides = []): array
    {
        return array_merge([
            'id' => self::UUID_A,
            'kind' => 'underpaid',
            'state' => 'open',
            'created_at' => '2026-11-03T09:12:00Z',
            'transfer' => self::adminTransfer(),
            'order' => self::order(['state' => 'underpaid', 'user_id' => self::USER_ID, 'funded' => 2440, 'due' => 60, 'seconds_left' => 0,
                'actions' => ['cancel' => false, 'remainder' => true, 'claim' => false, 'stars_link' => false]]),
            'stars_payment' => null,
            'details' => ['delta_cents' => 60],
            'suggestions' => [['order_ref' => self::REF, 'user_id' => self::USER_ID, 'state' => 'underpaid', 'due_cents' => 2200, 'value_cents' => 2140, 'match' => 'address']],
            'allowed' => ['accept_shortfall', 'to_credit', 'refunded'],
            'resolution' => null,
            'resolved_at' => null,
            'resolved_by' => null,
            'resolution_reason' => null,
        ], $overrides);
    }

    /**
     * @param  array<string, mixed>  $overrides
     * @return array<string, mixed>
     */
    public static function starsPayment(array $overrides = []): array
    {
        return array_merge([
            'id' => self::UUID_B,
            'charge_id' => 'stxAbCdEf0123456789',
            'order_ref' => self::REF,
            'user_id' => self::USER_ID,
            'payer_tg_id' => 777000111,
            'stars' => 2500,
            'state' => 'credited',
            'received_at' => '2026-11-03T09:20:00Z',
            'refund' => null,
        ], $overrides);
    }

    /**
     * @param  array<string, mixed>  $overrides
     * @return array<string, mixed>
     */
    public static function ledgerTxn(array $overrides = []): array
    {
        return array_merge([
            'id' => 41,
            'kind' => 'order.fulfil',
            'idem_key' => 'order.fulfil:'.self::UUID_A,
            'created_at' => '2026-11-03T09:10:00Z',
            'order_ref' => self::REF,
            'entries' => [
                ['account' => 'order:'.self::UUID_A, 'currency' => 'USD', 'amount' => 2500],
                ['account' => 'revenue:usd:elite', 'currency' => 'USD', 'amount' => -2500],
            ],
        ], $overrides);
    }

    /**
     * @param  array<string, mixed>  $overrides
     * @return array<string, mixed>
     */
    public static function priceSet(array $overrides = []): array
    {
        return array_merge([
            'version' => 1,
            'rich_usd_cents' => 1000,
            'elite_usd_cents' => 2500,
            'stars_per_usd' => 100,
            'created_at' => '2026-11-01T00:00:00Z',
            'created_by' => null,
            'reason' => 'initial prices',
        ], $overrides);
    }

    /**
     * @param  array<string, mixed>  $overrides
     * @return array<string, mixed>
     */
    public static function preview(array $overrides = []): array
    {
        return array_merge([
            'current_version' => 1,
            'products' => [
                ['code' => 'rich', 'usd_cents_old' => 1000, 'usd_cents_new' => 1200, 'stars_old' => 1000, 'stars_new' => 1200],
                ['code' => 'elite', 'usd_cents_old' => 2500, 'usd_cents_new' => 3000, 'stars_old' => 2500, 'stars_new' => 3000],
                ['code' => 'upgrade', 'usd_cents_old' => 1500, 'usd_cents_new' => 1800, 'stars_old' => 1500, 'stars_new' => 1800],
            ],
            'open_orders' => 2,
            'stars_margin_bps' => 2300,
        ], $overrides);
    }

    /** @return array<string, mixed> */
    public static function invariants(bool $ok = true, int $violations = 0, bool $unacknowledged = false): array
    {
        return ['id' => 7, 'finished_at' => '2026-11-03T09:00:00Z', 'ok' => $ok, 'unacknowledged' => $unacknowledged, 'violations' => $violations];
    }

    /**
     * @param  array<string, mixed>  $overrides
     * @return array<string, mixed>
     */
    public static function overview(array $overrides = []): array
    {
        $period = ['crypto' => 2500, 'stars' => 1000, 'credit' => 0];

        return array_merge([
            'orders' => ['open' => ['crypto' => 2, 'stars' => 1, 'credit' => 0], 'underpaid' => 1, 'review' => 0, 'fulfilled' => 9],
            'review' => ['open' => 2, 'oldest_seconds' => 3600, 'by_kind' => ['underpaid' => 1, 'late' => 1]],
            'revenue' => ['today' => $period, '7d' => $period, '30d' => $period],
            'refunds' => ['usd_cents' => 0, 'stars' => 0],
            'credit_outstanding_cents' => 300,
            'switches' => ['crypto' => true, 'stars' => true],
            'paused' => false,
            'price_version' => 1,
            'invariants' => self::invariants(),
            'outbox' => ['pending' => 0, 'dead' => 0],
        ], $overrides);
    }

    /**
     * @param  array<string, mixed>  $overrides
     * @return array<string, mixed>
     */
    public static function network(array $overrides = []): array
    {
        return array_merge([
            'code' => 'tron',
            'enabled' => true,
            'assets' => [['code' => 'TRX', 'enabled' => true, 'contract' => null], ['code' => 'USDT', 'enabled' => true, 'contract' => 'TR7NHqjeKQxGTCi8q8ZY4pL8otSzgjLj6t']],
            'address' => ['address' => self::TRON_ADDRESS, 'fingerprint' => 'ABCD-EFGH-JKMN-PQRS', 'state' => 'active', 'activated_at' => '2026-11-01T00:00:00Z', 'integrity' => 'ok'],
            'xpub' => null,
            'retired' => [],
        ], $overrides);
    }

    /** @return array<string, mixed> */
    public static function health(): array
    {
        return [
            'watchers' => [[
                'network' => 'tron', 'state' => 'degraded', 'head' => 66012345, 'finalized' => 66012326, 'lag' => 0, 'last_ok_at' => '2026-11-03T09:14:05Z',
                'last_error' => null, 'endpoints' => [['name' => 'a', 'state' => 'ok', 'last_error' => null], ['name' => 'b', 'state' => 'down', 'last_error' => 'timeout']],
            ]],
            'oracle' => [[
                'asset' => 'USDT', 'state' => 'live', 'median_e8' => 100010000, 'dispersion_bps' => 0, 'computed_at' => '2026-11-03T09:14:00Z',
                'sources' => [['source' => 'coinbase', 'rate_e8' => 100010000, 'age_seconds' => 41, 'accepted' => true], ['source' => 'kraken', 'rate_e8' => null, 'age_seconds' => 400, 'accepted' => false]],
            ]],
            'networks' => [self::network(), self::network(['code' => 'bitcoin', 'assets' => [['code' => 'BTC', 'enabled' => true, 'contract' => null]], 'address' => null,
                'xpub' => ['fingerprint' => 'WXYZ-0123-4567-89AB', 'state' => 'active', 'next_index' => 12, 'gap_limit' => 50, 'gap_used' => 3, 'integrity' => 'ok']])],
            'outbox' => ['core' => ['pending' => 0, 'dead' => 0], 'tgbot' => ['pending' => 1, 'dead' => 0]],
        ];
    }

    /**
     * @param  array<string, mixed>  $overrides
     * @return array<string, mixed>
     */
    public static function link(array $overrides = []): array
    {
        return array_merge([
            'linked' => true,
            'username' => 'alice_tg',
            'handle_shown' => true,
            'hidden' => false,
            'method' => 'deep_link',
            'linked_at' => '2026-11-03T09:00:00Z',
            'pending' => null,
        ], $overrides);
    }

    /** @return array<string, mixed> */
    public static function unlinked(): array
    {
        return ['linked' => false, 'username' => null, 'handle_shown' => false, 'hidden' => false, 'method' => null, 'linked_at' => null, 'pending' => null];
    }

    /** @return array<string, mixed> */
    public static function tgStatus(): array
    {
        return [
            'mode' => 'polling',
            'last_update_at' => '2026-11-03T09:14:00Z',
            'updates_pending' => ['payment' => 0, 'interactive' => 1, 'background' => 0],
            'ops_pending' => ['channel' => 0, 'private' => 0, 'probe' => 0],
            'channel' => ['id' => -1001234567890, 'rights_ok' => true, 'paused_until' => null, 'last_post_at' => '2026-11-03T09:10:00Z', 'queued' => 0],
            'feed' => ['after' => 991, 'lag_seconds' => 1],
            'stars' => ['enabled' => true],
            'announce' => ['enabled' => true],
        ];
    }

    /**
     * @param  array<string, mixed>  $overrides
     * @return array<string, mixed>
     */
    public static function announcement(array $overrides = []): array
    {
        return array_merge([
            'paste_id' => 'Ab3dE5gH9jK1',
            'state' => 'live',
            'reason' => null,
            'author_user_id' => self::USER_ID,
            'counted_at' => '2026-11-03T09:02:00Z',
            'posted_at' => '2026-11-03T09:02:05Z',
            'message_url' => 'https://t.me/doxlandnet/1234',
            'final_at' => null,
            'updated_at' => '2026-11-03T09:02:05Z',
        ], $overrides);
    }

    /**
     * @param  array<string, mixed>  $overrides
     * @return array<string, mixed>
     */
    public static function auditEntry(int $seq, string $prev, array $overrides = []): array
    {
        $entry = array_merge([
            'seq' => $seq,
            'at' => '2026-11-03T09:00:00Z',
            'actor_type' => 'admin',
            'actor_id' => self::USER_ID,
            'actor_name' => 'qa_admin',
            'action' => 'rank.set',
            'target_type' => 'account',
            'target_id' => self::USER_ID,
            'reason' => 'gift',
            'details' => ['rank' => 'elite'],
            'prev_hash' => $prev,
        ], $overrides);
        $entry['hash'] = hash('sha256', $prev.$seq);

        return $entry;
    }
}
