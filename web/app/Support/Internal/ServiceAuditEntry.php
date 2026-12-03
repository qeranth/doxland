<?php

declare(strict_types=1);

namespace App\Support\Internal;

use Carbon\CarbonImmutable;

final readonly class ServiceAuditEntry
{
    public const PAY_TARGETS = ['order', 'invoice', 'transfer', 'review', 'stars_payment', 'stars_refund', 'crypto_refund', 'grant', 'account',
        'price_set', 'address', 'xpub', 'network', 'watcher', 'invariants'];

    public const PAY_ACTORS = ['system', 'user', 'admin', 'operator', 'tgbot'];

    public const TG_ACTORS = ['system', 'user', 'admin', 'tgbot_user', 'pay'];

    public const TG_TARGETS = ['link', 'link_token', 'channel_message', 'announcement', 'stars_refund', 'bot'];

    /** @param array<string, string|int|bool|null> $details */
    public function __construct(
        public int $seq,
        public CarbonImmutable $at,
        public string $actorType,
        public string $actorId,
        public string $actorName,
        public string $action,
        public string $targetType,
        public string $targetId,
        public string $reason,
        public array $details,
        public string $prevHash,
        public string $hash,
    ) {}

    /**
     * @param  list<string>  $actors
     * @param  list<string>|null  $targets
     */
    public static function from(Reader $r, array $actors, ?array $targets): self
    {
        $r->require(['seq', 'at', 'actor_type', 'actor_id', 'actor_name', 'action', 'target_type', 'target_id', 'reason', 'details', 'prev_hash', 'hash']);

        return new self(
            $r->int('seq', 1),
            $r->time('at'),
            $r->enum('actor_type', $actors),
            $r->text('actor_id', 64),
            $r->text('actor_name', 64),
            $r->string('action', '/\A[a-z_]+(\.[a-z_]+)+\z/', 64),
            $targets === null ? $r->string('target_type', '/\A[a-z_]{1,32}\z/', 32) : $r->enum('target_type', $targets),
            $r->text('target_id', 64),
            $r->text('reason', 500),
            $r->scalars('details', 32),
            $r->string('prev_hash', '/\A[0-9a-f]{64}\z/', 64),
            $r->string('hash', '/\A[0-9a-f]{64}\z/', 64),
        );
    }

    /**
     * @param  list<string>  $actors
     * @param  list<string>|null  $targets
     * @return array{items: list<self>, next_before: int|null}
     */
    public static function page(Reader $r, array $actors, ?array $targets): array
    {
        $r->require(['items', 'next_before']);

        return [
            'items' => array_map(static fn (Reader $item): self => self::from($item, $actors, $targets), $r->objects('items', 100)),
            'next_before' => $r->nullableInt('next_before', 1),
        ];
    }

    /** @return array{ok: bool, checked: int, first_bad_seq: int|null} */
    public static function verification(Reader $r): array
    {
        $r->require(['ok', 'checked', 'first_bad_seq']);
        $ok = $r->bool('ok');
        $bad = $r->nullableInt('first_bad_seq', 1);
        if ($ok !== ($bad === null)) {
            $r->fail('first_bad_seq');
        }

        return ['ok' => $ok, 'checked' => $r->int('checked'), 'first_bad_seq' => $bad];
    }

    public function detailsText(): string
    {
        $parts = [];
        foreach ($this->details as $key => $value) {
            $parts[] = $key.'='.json_encode($value, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE);
        }

        return implode(' ', $parts);
    }
}
