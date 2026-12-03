<?php

declare(strict_types=1);

namespace App\Pay\Data;

use App\Support\Internal\Reader;
use Carbon\CarbonImmutable;

final readonly class PayInvariants
{
    /** @param 'ok'|'failed'|'unknown' $state */
    public function __construct(
        public string $state,
        public int $violations,
        public ?CarbonImmutable $lastRunAt,
        public bool $acknowledged,
    ) {}

    public static function from(?Reader $r): self
    {
        if ($r === null) {
            return new self('unknown', 0, null, false);
        }
        $r->require(['id', 'finished_at', 'ok', 'unacknowledged', 'violations']);
        $r->int('id', 1);
        $ok = $r->bool('ok');
        $violations = $r->int('violations', 0, 1_000_000);
        $unacknowledged = $r->bool('unacknowledged');
        if ($ok !== ($violations === 0) || ($ok && $unacknowledged)) {
            $r->fail('invariants');
        }

        return new self($ok ? 'ok' : 'failed', $violations, $r->time('finished_at'), ! $ok && ! $unacknowledged);
    }
}
