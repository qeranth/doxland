<?php

declare(strict_types=1);

namespace App\Pay\Data;

use App\Support\Internal\Reader;
use Carbon\CarbonImmutable;

final readonly class PayOverview
{
    public const PERIODS = ['today', '7d', '30d'];

    /**
     * @param  array<'today'|'7d'|'30d', array<'crypto'|'stars'|'credit', int>>  $revenue
     * @param  array<value-of<PayReviewItem::KINDS>, int>  $reviewByKind
     */
    public function __construct(
        public bool $cryptoEnabled,
        public bool $starsEnabled,
        public bool $paused,
        public int $priceVersion,
        public array $revenue,
        public int $refundsUsdCents,
        public int $refundsStars,
        public int $creditOutstandingCents,
        public int $openOrders,
        public int $underpaidOrders,
        public int $reviewOrders,
        public int $fulfilledOrders,
        public int $reviewOpen,
        public ?CarbonImmutable $reviewOldestAt,
        public array $reviewByKind,
        public int $outboxQueued,
        public int $outboxDead,
        public PayInvariants $invariants,
    ) {}

    public static function from(Reader $r): self
    {
        $r->require(['orders', 'review', 'revenue', 'refunds', 'credit_outstanding_cents', 'switches', 'paused', 'price_version', 'invariants', 'outbox']);
        $orders = $r->object('orders')->require(['open', 'underpaid', 'review', 'fulfilled']);
        $open = $orders->object('open')->require(PayOrder::METHODS);
        $review = $r->object('review')->require(['open', 'oldest_seconds', 'by_kind']);
        $periods = $r->object('revenue')->require(self::PERIODS);
        $revenue = [];
        foreach (self::PERIODS as $period) {
            $methods = $periods->object($period)->require(PayOrder::METHODS);
            foreach (PayOrder::METHODS as $method) {
                $revenue[$period][$method] = $methods->int($method, 0);
            }
        }
        $byKind = [];
        $kinds = $review->object('by_kind');
        foreach (PayReviewItem::KINDS as $kind) {
            if ($kinds->has($kind)) {
                $byKind[$kind] = $kinds->int($kind, 0);
            }
        }
        $refunds = $r->object('refunds')->require(['usd_cents', 'stars']);
        $switches = $r->object('switches')->require(['crypto', 'stars']);
        $outbox = $r->object('outbox')->require(['pending', 'dead']);
        $reviewOpen = $review->int('open', 0);
        $oldest = $review->nullableInt('oldest_seconds', 0, 31_622_400);
        if (($reviewOpen === 0) !== ($oldest === null)) {
            $r->fail('oldest_seconds');
        }

        return new self(
            $switches->bool('crypto'),
            $switches->bool('stars'),
            $r->bool('paused'),
            $r->int('price_version', 1),
            $revenue,
            $refunds->int('usd_cents', 0),
            $refunds->int('stars', 0),
            $r->int('credit_outstanding_cents', 0),
            $open->int('crypto', 0) + $open->int('stars', 0) + $open->int('credit', 0),
            $orders->int('underpaid', 0),
            $orders->int('review', 0),
            $orders->int('fulfilled', 0),
            $reviewOpen,
            $oldest === null ? null : CarbonImmutable::now('UTC')->subSeconds($oldest),
            $byKind,
            $outbox->int('pending', 0),
            $outbox->int('dead', 0),
            PayInvariants::from($r->nullableObject('invariants')),
        );
    }
}
