<?php

declare(strict_types=1);

namespace App\Pay\Data;

use App\Support\Internal\Reader;

final readonly class PayProduct
{
    public const CODES = ['rich', 'elite', 'upgrade'];

    public const REASONS = ['account_required', 'rank_not_eligible'];

    /**
     * @param  'rich'|'elite'|'upgrade'  $code
     * @param  'rich'|'elite'  $rankTo
     * @param  'account_required'|'rank_not_eligible'|null  $reason
     */
    public function __construct(
        public string $code,
        public string $rankTo,
        public int $usdCents,
        public int $stars,
        public bool $offered,
        public ?string $reason,
    ) {}

    public static function from(Reader $r): self
    {
        $r->require(['code', 'rank_to', 'usd_cents', 'stars', 'offered', 'reason']);
        $code = $r->enum('code', self::CODES);
        $rankTo = $r->enum('rank_to', PayOrder::RANKS);
        $offered = $r->bool('offered');
        $reason = $r->nullableEnum('reason', self::REASONS);
        if (($code === 'rich') !== ($rankTo === 'rich') || $offered === ($reason !== null)) {
            $r->fail('product');
        }

        return new self($code, $rankTo, $r->int('usd_cents', 1, 10_000_000), $r->int('stars', 1, 1_000_000), $offered, $reason);
    }
}
