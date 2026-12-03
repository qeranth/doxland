<?php

declare(strict_types=1);

namespace App\Pay\Data;

use App\Support\Internal\Reader;
use Carbon\CarbonImmutable;

final readonly class PayRankRow
{
    /** @param 'rich'|'elite' $rank */
    public function __construct(
        public string $userId,
        public string $rank,
        public int $version,
        public CarbonImmutable $changedAt,
    ) {}

    public static function from(Reader $r): self
    {
        $r->require(['user_id', 'rank', 'version', 'changed_at']);

        return new self($r->string('user_id', Reader::UUID), $r->enum('rank', PayOrder::RANKS), $r->int('version', 1), $r->time('changed_at'));
    }
}
