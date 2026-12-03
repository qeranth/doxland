<?php

declare(strict_types=1);

namespace App\Pay\Data;

use App\Support\Internal\Reader;
use App\Support\Internal\ServiceAuditEntry;
use Carbon\CarbonImmutable;

final readonly class PayOrder
{
    public const RANKS = ['rich', 'elite'];

    public const METHODS = ['crypto', 'stars', 'credit'];

    public const ORIGINS = ['site', 'bot'];

    public const CURRENCIES = ['USD', 'XTR'];

    public const STATES = ['open', 'underpaid', 'review', 'fulfilled', 'expired', 'cancelled', 'credited', 'refunded', 'reversed'];

    public const OPEN_STATES = ['open', 'underpaid', 'review'];

    public const FINAL_STATES = ['fulfilled', 'expired', 'cancelled', 'credited', 'refunded', 'reversed'];

    /**
     * @param  'rich'|'elite'|'upgrade'  $product
     * @param  'none'|'rich'  $rankFrom
     * @param  'rich'|'elite'  $rankTo
     * @param  'crypto'|'stars'|'credit'  $method
     * @param  'site'|'bot'  $origin
     * @param  'USD'|'XTR'  $currency
     * @param  value-of<self::STATES>  $state
     * @param  list<PayInvoice>  $invoices
     * @param  list<PayClaim>  $claims
     * @param  list<PayReviewItem>  $reviewItems
     * @param  list<PayLedgerTxn>  $ledger
     * @param  list<PayGrant>  $grants
     * @param  list<ServiceAuditEntry>  $audit
     */
    public function __construct(
        public string $ref,
        public string $product,
        public string $rankFrom,
        public string $rankTo,
        public string $method,
        public string $origin,
        public string $currency,
        public int $price,
        public int $creditAppliedCents,
        public int $funded,
        public int $due,
        public string $state,
        public CarbonImmutable $createdAt,
        public CarbonImmutable $expiresAt,
        public int $secondsLeft,
        public ?CarbonImmutable $settledAt,
        public array $invoices,
        public ?PayOrderStars $stars,
        public ?PayOrderReview $review,
        public PayOrderActions $actions,
        public ?string $userId = null,
        public array $claims = [],
        public array $reviewItems = [],
        public array $ledger = [],
        public array $grants = [],
        public array $audit = [],
    ) {}

    public static function detail(Reader $r): self
    {
        $r->require(['order', 'claims', 'review', 'ledger']);
        $o = self::from($r->object('order'), true);

        return new self(
            $o->ref, $o->product, $o->rankFrom, $o->rankTo, $o->method, $o->origin, $o->currency, $o->price, $o->creditAppliedCents,
            $o->funded, $o->due, $o->state, $o->createdAt, $o->expiresAt, $o->secondsLeft, $o->settledAt, $o->invoices, $o->stars,
            $o->review, $o->actions, $o->userId,
            claims: array_map(PayClaim::from(...), $r->objects('claims', 3)),
            reviewItems: array_map(PayReviewItem::from(...), $r->objects('review', 50)),
            ledger: array_map(PayLedgerTxn::from(...), $r->objects('ledger', 100)),
            grants: $r->has('grants') ? array_map(PayGrant::from(...), $r->objects('grants', 10)) : [],
            audit: $r->has('audit') ? array_map(
                static fn (Reader $item): ServiceAuditEntry => ServiceAuditEntry::from($item, ServiceAuditEntry::PAY_ACTORS, ServiceAuditEntry::PAY_TARGETS),
                $r->objects('audit', 200),
            ) : [],
        );
    }

    public static function from(Reader $r, bool $admin = false): self
    {
        $r->require(['ref', 'product', 'rank_from', 'rank_to', 'method', 'origin', 'currency', 'price', 'credit_applied_cents',
            'funded', 'due', 'state', 'created_at', 'expires_at', 'seconds_left', 'settled_at', 'invoices', 'stars', 'review', 'actions']);
        $product = $r->enum('product', PayProduct::CODES);
        $rankFrom = $r->enum('rank_from', ['none', 'rich']);
        $rankTo = $r->enum('rank_to', self::RANKS);
        $method = $r->enum('method', self::METHODS);
        $currency = $r->enum('currency', self::CURRENCIES);
        $origin = $r->enum('origin', self::ORIGINS);
        $state = $r->enum('state', self::STATES);
        $price = $r->int('price', 1, 100_000_000);
        $credit = $r->int('credit_applied_cents', 0, 100_000_000);
        $settledAt = $r->nullableTime('settled_at');
        $createdAt = $r->time('created_at');
        $expiresAt = $r->time('expires_at');
        $invoices = [];
        foreach ($r->objects('invoices', 3) as $index => $item) {
            $invoice = PayInvoice::from($item, $admin);
            if ($invoice->seq !== $index + 1) {
                $r->fail('invoices');
            }
            $invoices[] = $invoice;
        }
        $starsData = $r->nullableObject('stars');
        $stars = $starsData === null ? null : PayOrderStars::from($starsData, $state === 'open');
        $reviewData = $r->nullableObject('review');
        $consistent = match ($product) {
            'rich' => $rankFrom === 'none' && $rankTo === 'rich',
            'elite' => $rankFrom === 'none' && $rankTo === 'elite',
            'upgrade' => $rankFrom === 'rich' && $rankTo === 'elite',
        };
        if (! $consistent
            || ($method === 'stars') !== ($currency === 'XTR')
            || ($method === 'stars') !== ($stars !== null)
            || ($method !== 'crypto' && $invoices !== [])
            || ($method === 'stars' && $credit !== 0)
            || ($method === 'credit' && $credit !== $price)
            || $credit > $price
            || ($origin === 'bot' && $method !== 'stars')
            || in_array($state, self::OPEN_STATES, true) !== ($settledAt === null)
            || ! $expiresAt->greaterThan($createdAt)
            || ($stars !== null && $stars->stars !== $price)) {
            $r->fail('order');
        }

        return new self(
            $r->string('ref', Chains::REF),
            $product,
            $rankFrom,
            $rankTo,
            $method,
            $origin,
            $currency,
            $price,
            $credit,
            $r->int('funded', 0, 100_000_000_000),
            $r->int('due', 0, 100_000_000),
            $state,
            $createdAt,
            $expiresAt,
            $r->int('seconds_left', 0, 31_622_400),
            $settledAt,
            $invoices,
            $stars,
            $reviewData === null ? null : PayOrderReview::from($reviewData),
            PayOrderActions::from($r->object('actions')),
            $admin ? $r->require(['user_id'])->string('user_id', Reader::UUID) : null,
        );
    }

    public function isFinal(): bool
    {
        return in_array($this->state, self::FINAL_STATES, true);
    }

    public function latestInvoice(): ?PayInvoice
    {
        return $this->invoices === [] ? null : $this->invoices[count($this->invoices) - 1];
    }
}
