<?php

declare(strict_types=1);

namespace App\Pay\Data;

use App\Support\Internal\Reader;
use Carbon\CarbonImmutable;

final readonly class PayLedgerTxn
{
    public const KINDS = ['credit.reserve', 'credit.release', 'payment.crypto', 'payment.credit', 'payment.stars', 'order.fulfil',
        'order.to_credit', 'review.shortfall', 'refund.crypto', 'refund.unfulfilled', 'refund.stars', 'refund.stars_unfulfilled',
        'credit.refund', 'credit.forfeit', 'payment.reverse', 'order.unfulfil', 'reversal.writeoff'];

    /**
     * @param  value-of<self::KINDS>  $kind
     * @param  list<PayLedgerEntry>  $entries
     */
    public function __construct(
        public int $id,
        public string $kind,
        public string $idemKey,
        public CarbonImmutable $createdAt,
        public ?string $orderRef,
        public array $entries,
    ) {}

    public static function from(Reader $r): self
    {
        $r->require(['id', 'kind', 'idem_key', 'created_at', 'order_ref', 'entries']);
        $entries = array_map(PayLedgerEntry::from(...), $r->objects('entries', 16));
        $sums = [];
        foreach ($entries as $entry) {
            $sums[$entry->currency] = ($sums[$entry->currency] ?? 0) + $entry->amount;
        }
        if (count($entries) < 2 || array_filter($sums, static fn (int $sum): bool => $sum !== 0) !== []) {
            $r->fail('entries');
        }

        return new self(
            $r->int('id', 1),
            $r->enum('kind', self::KINDS),
            $r->string('idem_key', '/\A[A-Za-z0-9_.:-]{8,160}\z/', 160),
            $r->time('created_at'),
            $r->nullableString('order_ref', Chains::REF, 16),
            $entries,
        );
    }
}
