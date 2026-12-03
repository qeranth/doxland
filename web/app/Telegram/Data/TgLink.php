<?php

declare(strict_types=1);

namespace App\Telegram\Data;

use App\Support\Internal\Reader;
use Carbon\CarbonImmutable;

final readonly class TgLink
{
    public const METHODS = ['deep_link', 'widget'];

    public const TELEGRAM_USERNAME = '/\A[A-Za-z0-9_]{4,32}\z/';

    /**
     * @param  'deep_link'|'widget'|null  $method
     */
    public function __construct(
        public bool $linked,
        public ?string $username,
        public bool $handleShown,
        public bool $hidden,
        public ?string $method,
        public ?CarbonImmutable $linkedAt,
        public ?TgLinkPending $pending,
    ) {}

    public static function from(Reader $r): self
    {
        $r->require(['linked', 'username', 'handle_shown', 'hidden', 'method', 'linked_at', 'pending']);
        $linked = $r->bool('linked');
        $username = $r->nullableString('username', self::TELEGRAM_USERNAME, 32);
        $shown = $r->bool('handle_shown');
        $hidden = $r->bool('hidden');
        $method = $r->nullableEnum('method', self::METHODS);
        $linkedAt = $r->nullableTime('linked_at');
        $pendingData = $r->nullableObject('pending');
        $pending = $pendingData === null ? null : TgLinkPending::from($pendingData);
        if ($linked !== ($method !== null) || $linked !== ($linkedAt !== null) || ($linked && $pending !== null)
            || (! $linked && ($username !== null || $shown || $hidden)) || ($shown && ($hidden || $username === null))) {
            $r->fail('link');
        }

        return new self($linked, $username, $shown, $hidden, $method, $linkedAt, $pending);
    }
}
