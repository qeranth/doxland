<?php

declare(strict_types=1);

namespace App\Pay\Data;

use App\Support\Internal\Reader;
use Carbon\CarbonImmutable;

final readonly class PayStarsRefund
{
    public const KINDS = ['admin', 'auto', 'external'];

    public const STATES = ['requested', 'done', 'failed'];

    /**
     * @param  'admin'|'auto'|'external'  $kind
     * @param  'requested'|'done'|'failed'  $state
     */
    public function __construct(
        public string $kind,
        public string $state,
        public ?string $reason,
        public ?string $requestedBy,
        public ?string $lastError,
        public ?CarbonImmutable $doneAt,
    ) {}

    public static function from(Reader $r): self
    {
        $r->require(['kind', 'state', 'reason', 'requested_by', 'last_error', 'done_at']);
        $state = $r->enum('state', self::STATES);
        $doneAt = $r->nullableTime('done_at');
        if (($state === 'done') !== ($doneAt !== null)) {
            $r->fail('refund');
        }

        return new self(
            $r->enum('kind', self::KINDS),
            $state,
            $r->nullableText('reason', 500),
            $r->nullableString('requested_by', Reader::UUID, 36),
            $r->nullableString('last_error', Reader::CODE, 64),
            $doneAt,
        );
    }
}
