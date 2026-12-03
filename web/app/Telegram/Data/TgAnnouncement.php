<?php

declare(strict_types=1);

namespace App\Telegram\Data;

use App\Support\Internal\Reader;
use Carbon\CarbonImmutable;

final readonly class TgAnnouncement
{
    public const STATES = ['tracking', 'queued', 'live', 'retracting', 'retracted', 'skipped', 'dropped'];

    public const REASONS = ['gone', 'protected', 'suppressed', 'stale', 'moderated', 'not_public', 'expiring', 'expired', 'author',
        'flagged', 'reported', 'holding', 'scan', 'scan_pending', 'capped'];

    /**
     * @param  value-of<self::STATES>  $state
     * @param  value-of<self::REASONS>|null  $reason
     */
    public function __construct(
        public string $pasteId,
        public string $state,
        public ?string $reason,
        public ?string $authorUserId,
        public ?CarbonImmutable $countedAt,
        public ?CarbonImmutable $postedAt,
        public ?string $messageUrl,
        public ?CarbonImmutable $finalAt,
        public CarbonImmutable $updatedAt,
    ) {}

    public static function from(Reader $r, string $channelUsername): self
    {
        $r->require(['paste_id', 'state', 'reason', 'author_user_id', 'counted_at', 'posted_at', 'message_url', 'final_at', 'updated_at']);
        $state = $r->enum('state', self::STATES);
        $url = $r->nullableString('message_url', '#\Ahttps://t\.me/[A-Za-z0-9_]{5,32}/[1-9][0-9]{0,18}\z#', 80);
        if ($url !== null && ! str_starts_with(mb_strtolower($url), 'https://t.me/'.mb_strtolower($channelUsername).'/')) {
            $r->fail('message_url');
        }
        $finalAt = $r->nullableTime('final_at');
        if (in_array($state, ['retracted', 'skipped', 'dropped'], true) !== ($finalAt !== null)) {
            $r->fail('final_at');
        }

        return new self(
            $r->string('paste_id', '/\A[0-9A-Za-z]{12}\z/', 12),
            $state,
            $r->nullableEnum('reason', self::REASONS),
            $r->nullableString('author_user_id', Reader::UUID, 36),
            $r->nullableTime('counted_at'),
            $r->nullableTime('posted_at'),
            $url,
            $finalAt,
            $r->time('updated_at'),
        );
    }
}
